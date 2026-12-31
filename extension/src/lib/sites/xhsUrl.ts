/**
 * 小红书 URL 去敏：剥离 xsec_token / xsec_source 等分享令牌与跟踪参数，
 * 保留可识别笔记的规范路径（如 `https://www.xiaohongshu.com/explore/<noteId>`）。
 *
 * 正文提取、瀑布流卡片、快照链接与下载清单共用这一入口，避免同一 token 从不同路径落盘。
 */
const XHS_HOST_RE = /(^|\.)xiaohongshu\.com$/i;
const XHS_NOTE_PATH_RE =
  /^\/(?:explore\/[0-9a-f]{16,32}|discovery\/item\/[0-9a-f]{16,32}|user\/profile\/[^/]+\/[0-9a-f]{16,32})\/?$/i;
const XHS_TRACKING_EXACT = new Set([
  'fbclid', 'gclid', 'dclid', 'msclkid', 'yclid', 'gbraid', 'wbraid',
  'mc_cid', 'mc_eid', 'igshid', '_hsenc', '_hsmi', 'mkt_tok', 'vero_id',
  'oly_enc_id', 'oly_anon_id', 'spm', 'spm_id_from', 'scm', 'vd_source',
  'share', 'ref_src', 'ref_url', 'xhsshare', 'appuid', 'apptime',
  'author_share', 'red_id', 'redid', 'track_id',
]);

function isTrackingParam(key: string): boolean {
  const lower = key.toLowerCase();
  return (
    lower.startsWith('utm_') ||
    lower.startsWith('share_') ||
    lower.startsWith('app_share') ||
    lower.startsWith('xsec') ||
    XHS_TRACKING_EXACT.has(lower)
  );
}

type ParamDropMode = 'none' | 'sensitive' | 'tracking';

const MAX_SCAN_DEPTH = 64;
const MIN_SCAN_WORK_BYTES = 1024 * 1024;
const MAX_SCAN_WORK_BYTES = 512 * 1024 * 1024;
const SCAN_WORK_MULTIPLIER = 1024;
const MIN_SCAN_STEPS = 1024;
const MAX_SCAN_STEPS = 200000;

class ScanBudget {
  workUsed = 0;
  stepsUsed = 0;
  exhausted = false;
  readonly workLimit: number;
  readonly stepsLimit: number;

  constructor(inputLen: number) {
    this.workLimit = Math.min(
      MAX_SCAN_WORK_BYTES,
      Math.max(MIN_SCAN_WORK_BYTES, inputLen * SCAN_WORK_MULTIPLIER),
    );
    this.stepsLimit = Math.min(
      MAX_SCAN_STEPS,
      Math.max(MIN_SCAN_STEPS, inputLen * 8),
    );
  }

  charge(work: number, steps = 1): boolean {
    if (this.exhausted) return false;
    this.workUsed += work;
    this.stepsUsed += steps;
    if (this.workUsed > this.workLimit || this.stepsUsed > this.stepsLimit) {
      this.exhausted = true;
      return false;
    }
    return true;
  }

  isExhausted(): boolean {
    return this.exhausted;
  }
}

function isSensitiveXsecParam(key: string): boolean {
  const lower = key.trim().toLowerCase();
  return lower === 'xsec_token' || lower === 'xsec_source';
}

function shouldDropParamKey(key: string, mode: ParamDropMode): boolean {
  if (mode === 'none') return false;
  if (mode === 'sensitive') return isSensitiveXsecParam(key);
  return isTrackingParam(key);
}

function decodeMatchFixpointBudgeted(raw: string, budget: ScanBudget): string | null {
  if (isAsciiString(raw) && !raw.includes('&') && !raw.includes('%')) return raw;
  let current = raw;
  for (;;) {
    const before = current;
    const mapped = mapHostUnicode(current);
    const entities = decodeHtmlEntitiesLite(mapped);
    const percent = percentDecodeOnce(entities);
    if (!budget.charge(current.length + percent.length, 1)) return null;
    current = percent;
    if (current === before) break;
  }
  return current;
}

function decodeKeyForMatchBudgeted(raw: string, budget: ScanBudget): string | null {
  const trimmed = raw.trim();
  const decoded = decodeMatchFixpointBudgeted(trimmed, budget);
  if (decoded === null) return null;
  return decoded.trim();
}

/**
 * 返回小红书规范地址：剥离 xsec_token / xsec_source / share_* / utm_* 等分享与
 * 跟踪参数；笔记详情地址进一步收敛为纯路径（query 与 hash 全部去掉），
 * 其它站内链接（如话题 `/search?q=...`）保留非跟踪查询参数。
 * 非小红书地址或解析失败原样返回。
 */
export function cleanXhsUrl(raw: string): string {
  const value = (raw ?? '').trim();
  if (!value) return value;
  try {
    const url = new URL(value.replace(/&amp;/g, '&'));
    if (!XHS_HOST_RE.test(url.hostname)) return value;
    for (const key of Array.from(url.searchParams.keys())) {
      if (isTrackingParam(key) || /^(?:feature|channel_type|parent_page_channel_type)$/i.test(key)) {
        url.searchParams.delete(key);
      }
    }
    url.hash = '';
    if (XHS_NOTE_PATH_RE.test(url.pathname)) url.search = '';
    return url.href;
  } catch {
    return value;
  }
}

const URL_SUFFIX_CHARS = new Set(['.', ',', '!', '?', ';', ':', '_', '~', '*']);
const CHINESE_URL_DELIMITERS = '，。．、！？：）】》；';

function decodeHtmlEntitiesLite(input: string): string {
  if (!input.includes('&')) return input;
  let out = '';
  let i = 0;
  while (i < input.length) {
    if (input[i] === '&') {
      const entity = htmlEntityAt(input, i);
      if (entity) {
        out += entity[0];
        i += entity[1];
        continue;
      }
    }
    const code = input.codePointAt(i)!;
    const ch = String.fromCodePoint(code);
    out += ch;
    i += ch.length;
  }
  return out;
}

const HTML_NAMED_ENTITIES: Record<string, string> = {
  colon: ':',
  quest: '?',
  amp: '&',
  quot: '"',
  apos: "'",
  lt: '<',
  gt: '>',
  nbsp: '\u00a0',
  sol: '/',
  semi: ';',
  num: '#',
  percnt: '%',
  equals: '=',
  commat: '@',
  period: '.',
  comma: ',',
  plus: '+',
  lowbar: '_',
  excl: '!',
  ast: '*',
  tilde: '~',
  lpar: '(',
  rpar: ')',
  lsqb: '[',
  rsqb: ']',
  lcub: '{',
  rcub: '}',
  hyphen: '-',
  tab: String.fromCharCode(9),
  newline: String.fromCharCode(10),
};

function htmlEntityAt(raw: string, pos: number): [string, number] | null {
  if (raw[pos] !== '&') return null;
  const tail = raw.slice(pos + 1);
  const numeric = /^#(?:x([0-9a-f]+)|([0-9]+));?/i.exec(tail);
  if (numeric) {
    const cp = numeric[1] !== undefined ? parseInt(numeric[1], 16) : parseInt(numeric[2]!, 10);
    const ch = Number.isFinite(cp) && cp > 0 && cp <= 0x10ffff ? String.fromCodePoint(cp) : '\uFFFD';
    return [ch, 1 + numeric[0].length];
  }
  const semi = tail.indexOf(';');
  if (semi >= 0 && semi <= 32) {
    const ch = HTML_NAMED_ENTITIES[tail.slice(0, semi).toLowerCase()];
    if (ch !== undefined) return [ch, 1 + semi + 1];
  }
  return null;
}

function endsWithHtmlEntity(value: string): boolean {
  const amp = value.lastIndexOf('&');
  if (amp < 0) return false;
  const tail = value.slice(amp + 1);
  if (/^#(?:x[0-9a-f]+|[0-9]+);$/i.test(tail)) return true;
  if (!tail.endsWith(';')) return false;
  return HTML_NAMED_ENTITIES[tail.slice(0, -1).toLowerCase()] !== undefined;
}

function pushMappedChar(
  out: { text: string; map: ByteSpan[] },
  ch: string,
  start: number,
  end: number,
  syntheticSlash = false,
): void {
  out.text += ch;
  for (let k = 0; k < ch.length; k += 1) {
    out.map.push(syntheticSlash ? { start, end, syntheticSlash: true } : { start, end });
  }
}

function decodeEntitiesOnceWithMap(input: string): [string, ByteSpan[]] | null {
  if (!input.includes('&')) return null;
  const out: { text: string; map: ByteSpan[] } = { text: '', map: [] };
  let i = 0;
  let changed = false;
  while (i < input.length) {
    if (input[i] === '&') {
      const entity = htmlEntityAt(input, i);
      if (entity) {
        pushMappedChar(out, entity[0], i, i + entity[1]);
        i += entity[1];
        changed = true;
        continue;
      }
    }
    const code = input.codePointAt(i)!;
    const ch = String.fromCodePoint(code);
    pushMappedChar(out, ch, i, i + ch.length);
    i += ch.length;
  }
  return changed ? [out.text, out.map] : null;
}

function isAsciiString(input: string): boolean {
  for (let i = 0; i < input.length; i += 1) {
    if (input.charCodeAt(i) >= 0x80) return false;
  }
  return true;
}

function hexNibble(byte: number): number | null {
  if (byte >= 48 && byte <= 57) return byte - 48;
  if (byte >= 97 && byte <= 102) return byte - 97 + 10;
  if (byte >= 65 && byte <= 70) return byte - 65 + 10;
  return null;
}

/** 单层百分号解码按 UTF-8 字节解释，避免中文多字节序列被逐字节损坏。 */
function percentDecodeOnce(input: string): string {
  if (!input.includes('%')) return input;
  const bytes = new TextEncoder().encode(input);
  const out: number[] = [];
  for (let i = 0; i < bytes.length; i += 1) {
    if (bytes[i] === 0x25 && i + 2 < bytes.length) {
      const high = hexNibble(bytes[i + 1]!);
      const low = hexNibble(bytes[i + 2]!);
      if (high !== null && low !== null) {
        out.push((high << 4) | low);
        i += 2;
        continue;
      }
    }
    out.push(bytes[i]!);
  }
  return new TextDecoder('utf-8').decode(new Uint8Array(out));
}

function nfkcUrlChar(ch: string): string {
  if (ch === '\u3002' || ch === '\uFF61') return '.';
  const mapped = ch.normalize('NFKC');
  if (!mapped.includes('\u3002') && !mapped.includes('\uFF61')) return mapped;
  return mapped.replace(/[\u3002\uFF61]/g, '.');
}

function mapHostUnicode(input: string): string {
  let out = '';
  for (const ch of input) out += nfkcUrlChar(ch);
  return out;
}

function textLayerMentionsXhsUrl(text: string, budget: ScanBudget): boolean {
  if (!text) return false;
  const lower = text.toLowerCase();
  for (let i = 0; i + 1 < text.length; i += 1) {
    let start = -1;
    if (
      lower.startsWith('https://', i) &&
      (i === 0 || !/[a-z0-9]/i.test(text[i - 1]!))
    ) {
      start = i + 8;
    } else if (
      lower.startsWith('http://', i) &&
      (i === 0 || !/[a-z0-9]/i.test(text[i - 1]!))
    ) {
      start = i + 7;
    } else if (
      text[i] === '/' &&
      text[i + 1] === '/' &&
      i + 2 < text.length &&
      text[i + 2] !== '/'
    ) {
      start = i + 2;
    }
    if (start < 0) continue;
    let end = start;
    while (end < text.length && !/[\s/?#\\"'<>`|]/.test(text[end]!)) end += 1;
    if (end > start) {
      const authority = text.slice(start, end);
      if (classifyHost(extractHostRaw(authority), budget) === 'xhs') return true;
    }
  }
  return false;
}

function textMentionsXhsUrlBudgeted(text: string, budget: ScanBudget): boolean {
  if (!text) return false;
  let current = decodeMatchFixpointBudgeted(text, budget);
  if (current === null) return true;
  for (;;) {
    if (textLayerMentionsXhsUrl(current, budget)) return true;
    const next = percentDecodeOnce(current);
    if (!budget.charge(current.length + next.length, 1)) return true;
    if (next === current) break;
    current = next;
  }
  return false;
}

type HostClass = 'xhs' | 'other' | 'uncertain';

function extractHostRaw(authority: string): string {
  const hostPort = authority.slice(authority.lastIndexOf('@') + 1).trim();
  if (hostPort.startsWith('[')) return hostPort;
  const colon = hostPort.lastIndexOf(':');
  if (colon > 0) {
    const port = hostPort.slice(colon + 1);
    if (port === '' || /^\d+$/.test(port)) return hostPort.slice(0, colon);
  }
  return hostPort;
}

function sourceHostFallbackOther(rawHost: string, trimmed: string): boolean {
  return (
    trimmed.length > 0 &&
    !trimmed.startsWith('.') &&
    !trimmed.endsWith('.') &&
    (rawHost.length > 2048 ||
      Array.from(trimmed).length > 1024 ||
      trimmed.includes(',') ||
      /[^\x00-\x7f]/.test(rawHost) ||
      /[^\x00-\x7f]/.test(trimmed))
  );
}

function stripHostPortForClassify(host: string): string {
  const trimmed = host.trim();
  const hostPort = trimmed.slice(trimmed.lastIndexOf('@') + 1).trim();
  if (hostPort.startsWith('[')) return hostPort;
  const colon = hostPort.lastIndexOf(':');
  if (colon > 0) {
    const port = hostPort.slice(colon + 1);
    if (port === '' || /^\d+$/.test(port)) return hostPort.slice(0, colon);
  }
  return hostPort;
}

function longHostSuffixIsXhs(rawHost: string, budget: ScanBudget): boolean {
  const chars = Array.from(rawHost);
  const window = chars.length > 1024 ? chars.slice(-1024).join('') : rawHost;
  const mapped = decodeMatchFixpointBudgeted(window, budget);
  const value = mapped === null ? window : mapped;
  const trimmed = stripHostPortForClassify(value).trim().replace(/^\.+|\.+$/g, '').toLowerCase();
  return trimmed === 'xiaohongshu.com' || trimmed.endsWith('.xiaohongshu.com');
}

function classifyHostBudgeted(rawHost: string, budget: ScanBudget): HostClass {
  if (Array.from(rawHost).length > 2048) {
    if (longHostSuffixIsXhs(rawHost, budget)) return 'xhs';
    return 'other';
  }
  const mapped = decodeMatchFixpointBudgeted(rawHost, budget);
  if (mapped === null) return 'uncertain';
  const trimmed = mapped.trim().replace(/^\.+|\.+$/g, '').toLowerCase();
  const hostTrimmed = stripHostPortForClassify(trimmed);
  if (
    !hostTrimmed ||
    /[\s\u0000-\u001f]/.test(hostTrimmed) ||
    /[/?#]/.test(hostTrimmed) ||
    hostTrimmed.includes('..')
  ) {
    return 'uncertain';
  }
  try {
    const parsed = new URL(`http://${hostTrimmed}/`);
    const normalized = parsed.hostname.replace(/\.+$/g, '').toLowerCase();
    if (normalized === 'xiaohongshu.com' || normalized.endsWith('.xiaohongshu.com')) {
      return 'xhs';
    }
    if (
      !/^[a-z0-9._\-[\]:]+$/.test(normalized) ||
      normalized.includes('..') ||
      normalized.startsWith('.')
    ) {
      if (sourceHostFallbackOther(rawHost, trimmed)) return 'other';
      return 'uncertain';
    }
    return 'other';
  } catch {
    if (hostTrimmed === 'xiaohongshu.com' || hostTrimmed.endsWith('.xiaohongshu.com')) {
      return 'xhs';
    }
    if (sourceHostFallbackOther(rawHost, trimmed)) return 'other';
    return 'uncertain';
  }
}

function classifyHost(rawHost: string, budget: ScanBudget): HostClass {
  return classifyHostBudgeted(rawHost, budget);
}

function startsQuoteEntity(tail: string): boolean {
  const prefix = tail.slice(0, 8).toLowerCase();
  return (
    prefix.startsWith('&quot;') ||
    prefix.startsWith('&#34') ||
    prefix.startsWith('&apos;') ||
    prefix.startsWith('&#39')
  );
}

type QuoteTerminator = { kind: 'literal'; ch: string } | { kind: 'entity' };

function quoteTerminatorBefore(raw: string, start: number): QuoteTerminator | null {
  const before = raw.slice(0, start);
  const lower = before.toLowerCase();
  if (
    lower.endsWith('&quot;') ||
    lower.endsWith('&#34;') ||
    lower.endsWith('&apos;') ||
    lower.endsWith('&#39;')
  ) {
    return { kind: 'entity' };
  }
  if (before.endsWith('"')) return { kind: 'literal', ch: '"' };
  if (before.endsWith("'")) return { kind: 'literal', ch: "'" };
  return null;
}

/** 扫描 URL 候选终点：保留 query 中合法引号/花括号/不平衡括号/反斜杠并保留后缀。 */
function tailStartsXsecParam(tail: string): boolean {
  const prefix = tail.slice(0, 16).toLowerCase();
  for (const name of ['xsec_token', 'xsec_source']) {
    if (prefix.startsWith(name)) {
      const rest = prefix.slice(name.length);
      if (
        rest.length === 0 ||
        rest.startsWith('=') ||
        rest.startsWith('&') ||
        rest.startsWith(';')
      ) {
        return true;
      }
    }
  }
  return false;
}

function isFullwidthUrlPunct(ch: string): boolean {
  return CHINESE_URL_DELIMITERS.includes(ch);
}

function isPathBoundaryPunct(ch: string): boolean {
  return '。．！？；）】》'.includes(ch);
}

type PunctSuffixInfo = {
  hasNewUrl: boolean;
  lastTokenStart: number | null;
  stopUrlStart: number | null;
  incomplete: boolean;
};

type UrlStartKind = 'none' | 'scheme' | 'bare';

function skipAsciiWs(text: string, pos: number): number {
  let i = pos;
  while (i < text.length && /[\t\n\v\f\r ]/.test(text[i]!)) i += 1;
  return i;
}

function isCjkProseChar(ch: string): boolean {
  return /\p{Script=Han}|\p{Script=Hiragana}|\p{Script=Katakana}|\p{Script=Hangul}/u.test(ch);
}

function isHostLikeSingleLabel(label: string): boolean {
  const lower = label.toLowerCase();
  return lower === 'localhost' || lower === 'intranet';
}

function detectUrlStart(text: string, pos: number): UrlStartKind {
  if (pos >= text.length) return 'none';
  if (text.startsWith('//', pos)) return 'scheme';
  let i = pos;
  if (/^[A-Za-z]$/.test(text[i]!)) {
    i += 1;
    while (i < text.length && /^[A-Za-z0-9+.-]$/.test(text[i]!)) i += 1;
    if (i + 2 < text.length && text.startsWith('://', i)) return 'scheme';
  }
  i = pos;
  let labels = 0;
  let lastStart = pos;
  let lastLen = 0;
  let hasNonAscii = false;
  for (;;) {
    const labelStart = i;
    let labelHasAsciiAlnum = false;
    let labelHasCjk = false;
    while (i < text.length) {
      const cp = text.codePointAt(i)!;
      const ch = String.fromCodePoint(cp);
      if (/^[A-Za-z0-9_-]$/.test(ch)) {
        if (/^[A-Za-z0-9]$/.test(ch)) labelHasAsciiAlnum = true;
        i += 1;
        continue;
      }
      if (
        cp >= 0x80 &&
        !/[\s\u0000-\u001f\u007f-\u009f]/u.test(ch) &&
        !isFullwidthUrlPunct(ch) &&
        !'。．｡'.includes(ch)
      ) {
        hasNonAscii = true;
        if (isCjkProseChar(ch)) labelHasCjk = true;
        i += ch.length;
        continue;
      }
      break;
    }
    const len = i - labelStart;
    if (len === 0 || (labelHasCjk && labelHasAsciiAlnum)) return 'none';
    labels += 1;
    lastStart = labelStart;
    lastLen = len;
    if (i < text.length && text[i] === '.') {
      i += 1;
      continue;
    }
    break;
  }
  const last = text.slice(lastStart, lastStart + lastLen);
  if (labels < 2) {
    if (hasNonAscii || lastLen < 2 || !/^[A-Za-z0-9-]+$/.test(last)) return 'none';
    if (i >= text.length) return 'none';
    const next = text[i]!;
    if (next === '/') return 'bare';
    if (next === '?' || next === '#') {
      if (!isHostLikeSingleLabel(last)) return 'none';
      return 'bare';
    }
    if (next === ':') {
      let j = i + 1;
      while (j < text.length && /^[0-9]$/.test(text[j]!)) j += 1;
      if (j > i + 1) return 'bare';
    }
    return 'none';
  }
  if (lastLen < 2 || !/^[\p{Alphabetic}]+$/u.test(last)) return 'none';
  if (i >= text.length) return 'bare';
  const next = text[i]!;
  if ('/?#: \t\r\n<>"\'`|'.includes(next)) return 'bare';
  return 'none';
}

function lookaheadStartsUrl(raw: string, pos: number, budget: ScanBudget): boolean {
  const j = skipAsciiWs(raw, pos);
  if (j >= raw.length) return false;
  if (detectUrlStart(raw, j) !== 'none') return true;
  let end = j;
  while (end < raw.length && end < j + 256) {
    const ch = raw[end]!;
    if (/[\t\n\v\f\r ]/.test(ch) || ['<', '>', '`', '|'].includes(ch)) break;
    end += ch.length;
  }
  if (end <= j) return false;
  const token = raw.slice(j, end);
  if (/[^\x00-\x7f]/.test(token)) {
    if (!budget.charge(token.length * 2, 1)) return false;
    const normalized = normalizeDetectionView(rootView(token), budget);
    if (normalized.complete) {
      const cleaned = textWithoutSyntheticSlash(normalized.view, 0, normalized.view.text.length);
      const start = skipAsciiWs(cleaned, 0);
      if (detectUrlStart(cleaned, start) !== 'none') return true;
    }
  }
  return false;
}

function findScanHardEnd(
  raw: string,
  from: number,
  quote: QuoteTerminator | null,
  budget: ScanBudget,
): [number, number | null] {
  let i = Math.min(from, raw.length);
  while (i < raw.length) {
    const ch = raw[i]!;
    if (/[\n\r<>`|]/.test(ch)) break;
    if (quote) {
      if (quote.kind === 'literal' && ch === quote.ch) break;
      if (quote.kind === 'entity' && ch === '&' && startsQuoteEntity(raw.slice(i))) break;
    }
    if (/[\t\n\v\f\r ]/.test(ch)) {
      if (i > from && lookaheadStartsUrl(raw, i, budget)) return [i, i];
      if (skipAsciiWs(raw, i) >= raw.length) break;
      i += 1;
      continue;
    }
    i += 1;
  }
  return [i, null];
}

function rawSuffixStartsUrlKind(
  raw: string,
  after: number,
  budget: ScanBudget,
): UrlStartKind {
  const j = skipAsciiWs(raw, after);
  if (j >= raw.length) return 'none';
  const quickKind = detectUrlStart(raw, j);
  if (quickKind !== 'none') return quickKind;
  if (raw.charCodeAt(j) < 0x80) return 'none';
  let end = j;
  while (end < raw.length && end < j + 256) {
    const ch = raw[end]!;
    if (/[\t\n\v\f\r ]/.test(ch) || ['<', '>', '`', '|'].includes(ch)) break;
    if (isFullwidthUrlPunct(ch)) return 'none';
    end += ch.length;
  }
  if (end <= j) return 'none';
  if (!budget.charge((end - j) * 2, 1)) return 'none';
  const normalized = normalizeDetectionView(rootView(raw.slice(j, end)), budget);
  if (!normalized.complete) return 'none';
  const cleaned = textWithoutSyntheticSlash(normalized.view, 0, normalized.view.text.length);
  const start = skipAsciiWs(cleaned, 0);
  return detectUrlStart(cleaned, start);
}

function punctInAuthority(raw: string, start: number, pos: number): boolean {
  const before = raw.slice(Math.min(start, raw.length), Math.min(pos, raw.length));
  const lower = before.toLowerCase();
  let restStart = 0;
  if (lower.startsWith('https://')) restStart = 8;
  else if (lower.startsWith('http://')) restStart = 7;
  else if (lower.startsWith('https:/')) restStart = 7;
  else if (lower.startsWith('http:/')) restStart = 6;
  else if (before.startsWith('//')) restStart = 2;
  else if (before.startsWith('/')) restStart = 1;
  else if (lower.includes('://')) {
    const idx = lower.indexOf('://');
    if (idx > 0 && validStructuralScheme(lower.slice(0, idx))) restStart = idx + 3;
  } else if (lower.includes(':/')) {
    const idx = lower.indexOf(':/');
    if (idx > 0 && validStructuralScheme(lower.slice(0, idx))) restStart = idx + 2;
  }
  const rest = before.slice(Math.min(restStart, before.length));
  return !['/', '?', '#', String.fromCharCode(92)].some((ch) => rest.includes(ch));
}

type UrlScanState = 'authority' | 'path' | 'query' | 'fragment';

function scanAuthorityContentStart(raw: string, start: number): number {
  const prefix = raw.slice(start, start + 16).toLowerCase();
  if (prefix.startsWith('https://')) return start + 8;
  if (prefix.startsWith('http://')) return start + 7;
  if (prefix.startsWith('https:/')) return start + 7;
  if (prefix.startsWith('http:/')) return start + 6;
  if (prefix.startsWith('//')) return start + 2;
  if (prefix.startsWith('/')) return start + 1;
  return start;
}

function startsPercentQueryMarker(raw: string, pos: number): boolean {
  const rest = raw.slice(pos, pos + 9);
  if (rest.length >= 3 && rest.slice(0, 3).toLowerCase() === '%3f') return true;
  if (rest.length >= 9 && rest.toLowerCase() === '%ef%bc%9f') return true;
  return false;
}

function queryWsContinues(raw: string, pos: number): boolean {
  let j = pos;
  while (j < raw.length && (raw[j] === ' ' || raw[j] === '\t')) j += 1;
  if (j >= raw.length) return false;
  let tail = raw.slice(j);
  if (tail.startsWith('&') || tail.startsWith(';')) tail = tail.slice(1);
  return tailStartsXsecParam(tail);
}

function suffixHasOuterAmpXsec(text: string, pos: number): boolean {
  let i = Math.min(pos, text.length);
  while (i < text.length) {
    const ch = text[i]!;
    if (/[\t\n\v\f\r ]/.test(ch) || ['?', '#', '<', '>', '`', '|', '"', "'"].includes(ch)) {
      return false;
    }
    if (ch === '&' && tailStartsXsecParam(text.slice(i + 1))) return true;
    i += String.fromCodePoint(text.codePointAt(i)!).length;
  }
  return false;
}

function analyzeFullwidthPunctSuffix(
  raw: string,
  after: number,
  quote: QuoteTerminator | null,
  budget: ScanBudget,
  inAuthority: boolean,
): PunctSuffixInfo {
  const [hardEnd, boundary] = findScanHardEnd(raw, after, quote, budget);
  if (after >= hardEnd) {
    return {
      hasNewUrl: false,
      lastTokenStart: null,
      stopUrlStart: null,
      incomplete: false,
    };
  }
  const segment = raw.slice(after, hardEnd);
  const normalized = normalizeDetectionView(rootView(segment), budget);
  if (
    !normalized.complete ||
    budget.isExhausted() ||
    !budget.charge(segment.length + normalized.view.text.length, 1)
  ) {
    return {
      hasNewUrl: false,
      lastTokenStart: Number.MAX_SAFE_INTEGER,
      stopUrlStart: null,
      incomplete: true,
    };
  }
  const startClean = textWithoutSyntheticSlash(
    normalized.view,
    0,
    normalized.view.text.length,
  );
  const startPos = skipAsciiWs(startClean, 0);
  const startKind = detectUrlStart(startClean, startPos);
  const hasNewUrl =
    (startKind === 'scheme' || (startKind === 'bare' && !inAuthority)) &&
    !suffixHasOuterAmpXsec(startClean, startPos);
  if (hasNewUrl) {
    return {
      hasNewUrl: true,
      lastTokenStart: null,
      stopUrlStart: null,
      incomplete: false,
    };
  }
  const text = normalized.view.text;
  const lower = text.toLowerCase();
  let lastNorm: number | null = null;
  for (const needle of ['xsec_token', 'xsec_source']) {
    let pos = 0;
    while (pos < lower.length) {
      const rel = lower.slice(pos).indexOf(needle);
      if (rel < 0) break;
      const idx = pos + rel;
      if (idx < normalized.view.map.length) {
        lastNorm = lastNorm === null ? idx : Math.max(lastNorm, idx);
      }
      pos = idx + needle.length;
    }
  }
  return {
    hasNewUrl: false,
    lastTokenStart:
      lastNorm === null
        ? null
        : after + (normalized.view.map[lastNorm]?.start ?? 0),
    stopUrlStart: boundary,
    incomplete: false,
  };
}

function suffixHasUrlStart(raw: string, from: number): boolean {
  let i = Math.min(from, raw.length);
  const limit = Math.min(raw.length, from + 4096);
  while (i < limit) {
    while (i < limit && /\s/.test(raw[i]!)) i += 1;
    if (i >= limit) break;
    if (['<', '>', '`', '|'].includes(raw[i]!)) break;
    if (detectUrlStart(raw, i) !== 'none') return true;
    while (i < limit && !/\s/.test(raw[i]!) && !['<', '>', '`', '|'].includes(raw[i]!)) {
      i += String.fromCodePoint(raw.codePointAt(i)!).length;
    }
  }
  return false;
}

function scanUrlEnd(
  raw: string,
  start: number,
  quote: QuoteTerminator | null,
  budget: ScanBudget,
): [number, number] {
  let i = Math.min(start, raw.length);
  let paren = 0;
  let bracket = 0;
  let brace = 0;
  let punctInfo: PunctSuffixInfo | null = null;
  let crossedFullwidthPunct = false;
  let pathColonCrossed = false;
  let state: UrlScanState = 'authority';
  const authorityStart = scanAuthorityContentStart(raw, start);
  while (i < raw.length) {
    if (punctInfo && punctInfo.stopUrlStart !== null && i >= punctInfo.stopUrlStart) {
      break;
    }
    const ch = raw[i]!;
    if (/[\t\n\v\f\r ]/.test(ch)) {
      if (state === 'path' && pathColonCrossed && suffixHasUrlStart(raw, i)) break;
      const queryWs = queryWsContinues(raw, i);
      const lookaheadUrlPos = skipAsciiWs(raw, i);
      const lookaheadNewUrl =
        lookaheadUrlPos > i &&
        lookaheadUrlPos < raw.length &&
        detectUrlStart(raw, lookaheadUrlPos) !== 'none';
      if (
        (state === 'query' || state === 'fragment') &&
        (ch === ' ' || ch === '\t') &&
        lookaheadNewUrl
      ) {
        break;
      }
      if (!((crossedFullwidthPunct && (ch === ' ' || ch === '\t')) || queryWs)) break;
      const stop = punctInfo?.stopUrlStart ?? null;
      if (stop !== null) {
        let j = i;
        while (j < raw.length && j < stop && /[\t\n\v\f\r ]/.test(raw[j]!)) j += 1;
        if (j === stop) break;
      }
      i += 1;
      continue;
    } else if (['<', '>', '`', '|'].includes(ch)) break;
    if (quote) {
      if (quote.kind === 'literal' && ch === quote.ch) break;
      if (quote.kind === 'entity' && ch === '&' && startsQuoteEntity(raw.slice(i))) break;
    }
    if (isFullwidthUrlPunct(ch)) {
      if (ch === '：') {
        const tail = raw.slice(i + ch.length);
        if (tail.startsWith('/') || tail.startsWith('／')) {
          i += 1;
          continue;
        }
      }
      if ((state === 'query' || state === 'fragment') && ch === '：') {
        crossedFullwidthPunct = true;
        i += 1;
        continue;
      }
      if (state === 'path' && ch === '：') {
        crossedFullwidthPunct = true;
        pathColonCrossed = true;
        i += 1;
        continue;
      }
      if (punctInfo) {
        const kind = rawSuffixStartsUrlKind(raw, i + ch.length, budget);
        if (
          kind === 'scheme' ||
          (kind === 'bare' && !punctInAuthority(raw, start, i))
        ) {
          break;
        }
      }
      if (!punctInfo) {
        const inAuthority = punctInAuthority(raw, start, i);
        punctInfo = analyzeFullwidthPunctSuffix(
          raw,
          i + ch.length,
          quote,
          budget,
          inAuthority,
        );
      }
      if (punctInfo.hasNewUrl) break;
      const crosses =
        punctInfo.incomplete ||
        (punctInfo.lastTokenStart !== null &&
          punctInfo.lastTokenStart >= i + ch.length);
      if (state === 'path' && ch !== '：' && isPathBoundaryPunct(ch) && !crosses) {
        break;
      }
      if (!crosses) break;
      crossedFullwidthPunct = true;
      if (ch === '？') state = 'query';
      i += 1;
      continue;
    }
    if (i >= authorityStart) {
      if (ch === '/') {
        if (state === 'authority') state = 'path';
      } else if (ch === '?') state = 'query';
      else if (ch === '#') state = 'fragment';
      else if (ch === '\\') {
        if (state === 'authority') state = 'path';
      } else if (ch === '%') {
        if (!(state === 'query' || state === 'fragment') && startsPercentQueryMarker(raw, i)) {
          state = 'query';
        }
      }
    }
    if (ch === '(') paren += 1;
    else if (ch === ')') paren -= 1;
    else if (ch === '[') bracket += 1;
    else if (ch === ']') bracket -= 1;
    else if (ch === '{') brace += 1;
    else if (ch === '}') brace -= 1;
    i += 1;
  }
  const rawEnd = i;
  let suffixStart = rawEnd;
  for (;;) {
    if (suffixStart <= start) break;
    const ch = raw[suffixStart - 1]!;
    if (ch === ')' && paren < 0) {
      suffixStart -= 1;
      paren += 1;
      continue;
    }
    if (ch === ']' && bracket < 0) {
      suffixStart -= 1;
      bracket += 1;
      continue;
    }
    if (ch === '}' && brace < 0) {
      suffixStart -= 1;
      brace += 1;
      continue;
    }
    break;
  }
  while (suffixStart > start && URL_SUFFIX_CHARS.has(raw[suffixStart - 1]!)) {
    if (raw[suffixStart - 1] === ';' && endsWithHtmlEntity(raw.slice(start, suffixStart))) {
      break;
    }
    suffixStart -= 1;
  }
  return [suffixStart, rawEnd];
}

type ByteSpan = { start: number; end: number; syntheticSlash?: boolean };

const utf8Encoder = new TextEncoder();

function decodePercentOnceWithMap(input: string): [string, ByteSpan[]] | null {
  const bytes = utf8Encoder.encode(input);
  const inputByteMap: ByteSpan[] = [];
  let rawIndex = 0;
  for (const ch of input) {
    const chBytes = utf8Encoder.encode(ch).length;
    for (let k = 0; k < chBytes; k += 1) {
      inputByteMap.push({ start: rawIndex, end: rawIndex + ch.length });
    }
    rawIndex += ch.length;
  }
  const outBytes: number[] = [];
  const outRawMap: ByteSpan[] = [];
  let i = 0;
  while (i < bytes.length) {
    if (bytes[i] === 0x25 && i + 2 < bytes.length) {
      const high = hexNibble(bytes[i + 1]!);
      const low = hexNibble(bytes[i + 2]!);
      if (high !== null && low !== null) {
        outBytes.push((high << 4) | low);
        outRawMap.push({
          start: inputByteMap[i]!.start,
          end: inputByteMap[i + 2]!.end,
        });
        i += 3;
        continue;
      }
    }
    outBytes.push(bytes[i]!);
    outRawMap.push(inputByteMap[i]!);
    i += 1;
  }
  let decoded = '';
  const utf16Map: ByteSpan[] = [];
  const pushChar = (ch: string, start: number, end: number) => {
    decoded += ch;
    for (let k = 0; k < ch.length; k += 1) utf16Map.push({ start, end });
  };
  const spanFor = (from: number, to: number): ByteSpan => ({
    start: outRawMap[from]?.start ?? 0,
    end: outRawMap[to]?.end ?? input.length,
  });
  let cursor = 0;
  while (cursor < outBytes.length) {
    const first = outBytes[cursor]!;
    if (first < 0x80) {
      const span = spanFor(cursor, cursor);
      pushChar(String.fromCharCode(first), span.start, span.end);
      cursor += 1;
      continue;
    }
    let need = 0;
    let cp = 0;
    let min = 0;
    if (first >= 0xc2 && first <= 0xdf) {
      need = 2;
      cp = first & 0x1f;
      min = 0x80;
    } else if (first >= 0xe0 && first <= 0xef) {
      need = 3;
      cp = first & 0x0f;
      min = 0x800;
    } else if (first >= 0xf0 && first <= 0xf4) {
      need = 4;
      cp = first & 0x07;
      min = 0x10000;
    }
    let valid = need > 0 && cursor + need <= outBytes.length;
    if (valid) {
      for (let k = 1; k < need; k += 1) {
        const next = outBytes[cursor + k]!;
        if ((next & 0xc0) !== 0x80) {
          valid = false;
          break;
        }
        cp = (cp << 6) | (next & 0x3f);
      }
    }
    if (valid && (cp < min || cp > 0x10ffff || (cp >= 0xd800 && cp <= 0xdfff))) valid = false;
    if (valid) {
      const span = spanFor(cursor, cursor + need - 1);
      pushChar(String.fromCodePoint(cp), span.start, span.end);
      cursor += need;
      continue;
    }
    const span = spanFor(cursor, cursor);
    pushChar('\uFFFD', span.start, span.end);
    cursor += 1;
  }
  return [decoded, utf16Map];
}

function applyRawSpans(raw: string, spans: ByteSpan[]): string {
  if (!spans.length) return raw;
  const sorted = spans
    .slice()
    .sort((a, b) => a.start - b.start || a.end - b.end);
  let out = '';
  let cursor = 0;
  for (const span of sorted) {
    const start = Math.max(0, Math.min(raw.length, span.start));
    const end = Math.max(0, Math.min(raw.length, span.end));
    if (start >= end || end <= cursor) continue;
    const from = Math.max(start, cursor);
    if (from > cursor) out += raw.slice(cursor, from);
    cursor = end;
  }
  if (cursor < raw.length) out += raw.slice(cursor);
  return out;
}

function decodeEscapesWithMap(input: string): [string, ByteSpan[]] {
  let text = '';
  const map: ByteSpan[] = [];
  const pushChar = (ch: string, start: number, end: number) => {
    text += ch;
    for (let k = 0; k < ch.length; k += 1) map.push({ start, end });
  };
  let i = 0;
  while (i < input.length) {
    const ch = input[i]!;
    const control = controlCssEscapeAt(input, i);
    if (control !== null) {
      pushChar(control[0], i, control[1]);
      i = control[1];
      continue;
    }
    if (ch === '\\' && i + 1 < input.length) {
      const next = input[i + 1]!;
      if (next === 'u' && i + 6 <= input.length) {
        const hex = input.slice(i + 2, i + 6);
        if (/^[0-9a-fA-F]{4}$/.test(hex)) {
          pushChar(String.fromCodePoint(parseInt(hex, 16)), i, i + 6);
          i += 6;
          continue;
        }
      }
      if (next === 'x' && i + 4 <= input.length) {
        const hex = input.slice(i + 2, i + 4);
        if (/^[0-9a-fA-F]{2}$/.test(hex)) {
          pushChar(String.fromCodePoint(parseInt(hex, 16)), i, i + 4);
          i += 4;
          continue;
        }
      }
      if (/[0-9a-fA-F]/.test(next)) {
        let end = i + 1;
        while (end < input.length && end < i + 7 && /[0-9a-fA-F]/.test(input[end]!)) end += 1;
        let rawEnd = end;
        if (rawEnd < input.length) {
          if (input[rawEnd] === '\r' && input[rawEnd + 1] === '\n') rawEnd += 2;
          else if (/\s/.test(input[rawEnd]!)) rawEnd += 1;
        }
        const cp = parseInt(input.slice(i + 1, end), 16);
        const chr = String.fromCodePoint(cp === 0 || cp > 0x10ffff ? 0xfffd : cp);
        pushChar(chr, i, rawEnd);
        i = rawEnd;
        continue;
      }
      if (next !== '\n' && next !== '\r') {
        const chStr = String.fromCodePoint(input.codePointAt(i + 1)!);
        pushChar(chStr, i, i + 1 + chStr.length);
        i += 1 + chStr.length;
        continue;
      }
    }
    const chStr = String.fromCodePoint(input.codePointAt(i)!);
    pushChar(chStr, i, i + chStr.length);
    i += chStr.length;
  }
  return [text, map];
}

function controlCssEscapeAt(raw: string, i: number): [string, number] | null {
  if (i >= raw.length) return null;
  const code = raw.charCodeAt(i);
  let digits = '';
  if (code === 0) {
    digits = '0';
  } else if (code >= 1 && code <= 9) {
    digits = String.fromCharCode(0x30 + code);
  } else if (code >= 0x10 && code <= 0x1f) {
    digits = code.toString(8);
  } else {
    return null;
  }
  let j = i + 1;
  while (j < raw.length && digits.length < 6 && /^[0-9a-fA-F]$/.test(raw[j]!)) {
    digits += raw[j]!;
    j += 1;
  }
  if (digits.length < 2) return null;
  const cp = parseInt(digits, 16);
  if (!Number.isFinite(cp) || cp < 0x20 || cp > 0x7e) return null;
  let end = j;
  if (end < raw.length) {
    if (raw[end] === '\r' && raw[end + 1] === '\n') end += 2;
    else if (/\s/.test(raw[end]!)) end += 1;
  }
  return [String.fromCharCode(cp), end];
}

function hasControlCssEscape(raw: string): boolean {
  for (let i = 0; i < raw.length; i += 1) {
    if (controlCssEscapeAt(raw, i) !== null) return true;
  }
  return false;
}

function collectDecodedCandidateViewSpans(
  view: LayerView,
  start: number,
  end: number,
  depth: number,
  budget: ScanBudget,
  out: ByteSpan[],
): void {
  if (depth > MAX_SCAN_DEPTH || start >= end || end > view.text.length) return;
  const candidateView = viewSlice(view, start, end);
  const spans = cleanViewCandidate(candidateView, depth + 1, true, budget);
  if (spans) out.push(...spans);
}

function collectDecodedViewRedactions(
  view: LayerView,
  depth: number,
  budget: ScanBudget,
  out: ByteSpan[],
): void {
  if (!view.text || depth > MAX_SCAN_DEPTH || budget.isExhausted()) return;
  if (!budget.charge(view.text.length * 2, 1)) return;
  const decoded = view.text;
  const lower = decoded.toLowerCase();
  let i = 0;
  while (i + 1 < decoded.length) {
    if (budget.isExhausted()) return;
    let start = -1;
    if (
      lower.startsWith('http://', i) &&
      (i === 0 || !/[a-z0-9]/i.test(decoded[i - 1]!))
    ) {
      start = i;
    } else if (
      lower.startsWith('https://', i) &&
      (i === 0 || !/[a-z0-9]/i.test(decoded[i - 1]!))
    ) {
      start = i;
    } else if (
      lower.startsWith('https:/', i) &&
      !lower.startsWith('https://', i) &&
      (i === 0 || !/[a-z0-9]/i.test(decoded[i - 1]!))
    ) {
      start = i;
    } else if (
      lower.startsWith('http:/', i) &&
      !lower.startsWith('http://', i) &&
      (i === 0 || !/[a-z0-9]/i.test(decoded[i - 1]!))
    ) {
      start = i;
    } else if (
      decoded[i] === '/' &&
      decoded[i + 1] === '/' &&
      i + 2 < decoded.length &&
      decoded[i + 2] !== '/'
    ) {
      start = i;
    } else if (
      decoded[i] === '/' &&
      decoded[i + 1] !== '/' &&
      (i === 0 || !/[a-z0-9]/i.test(decoded[i - 1]!))
    ) {
      start = i;
    }
    if (start < 0) {
      i += 1;
      continue;
    }
    const [suffixStart] = scanUrlEnd(
      decoded,
      start,
      quoteTerminatorBefore(decoded, start),
      budget,
    );
    const candidateEnd = Math.min(Math.max(suffixStart, start + 1), decoded.length);
    collectDecodedCandidateViewSpans(view, start, candidateEnd, depth, budget, out);
    i = Math.max(candidateEnd, start + 1);
  }
  const normalized = normalizeDetectionView(view, budget);
  if (!normalized.complete || budget.isExhausted()) return;
  const norm = normalized.view;
  const normLower = norm.text.toLowerCase();
  const needle = 'xiaohongshu.com';
  let search = 0;
  while (search + needle.length <= normLower.length) {
    if (budget.isExhausted()) return;
    const rel = normLower.indexOf(needle, search);
    if (rel < 0) break;
    const at = rel;
    const hostEnd = at + needle.length;
    let hostStart = at;
    while (hostStart > 0) {
      const prev = norm.text[hostStart - 1]!;
      if (/[a-zA-Z0-9._%-]/.test(prev)) {
        hostStart -= 1;
        continue;
      }
      if (prev === '/' && norm.map[hostStart - 1]?.syntheticSlash) {
        hostStart -= 1;
        continue;
      }
      break;
    }
    const hostHasSyntheticSlash = norm.map
      .slice(hostStart, Math.min(hostEnd, norm.map.length))
      .some((span) => !!span.syntheticSlash);
    let validBoundary = true;
    if (hostStart > 0) {
      const prev = norm.text[hostStart - 1]!;
      if (
        /[a-zA-Z0-9._%-]/.test(prev) ||
        (('/:').includes(prev) && !(hostHasSyntheticSlash && prev === '/'))
      ) {
        validBoundary = false;
      }
    }
    if (validBoundary) {
      const [suffixStart] = scanUrlEnd(
        norm.text,
        hostStart,
        quoteTerminatorBefore(norm.text, hostStart),
        budget,
      );
      if (suffixStart > hostStart) {
        collectDecodedCandidateViewSpans(norm, hostStart, suffixStart, depth, budget, out);
      }
    }
    search = at + needle.length;
  }
}

function scrubEscapedUrls(
  raw: string,
  depth: number,
  budget: ScanBudget,
): string {
  if ((!raw.includes('\\') && !hasControlCssEscape(raw)) || depth > MAX_SCAN_DEPTH) {
    return raw;
  }
  if (!budget.charge(raw.length * 4, 2)) return '';
  const [decoded, map] = decodeEscapesWithMap(raw);
  if (decoded === raw) return raw;
  const decodedView: LayerView = { text: decoded, map };
  const spans: ByteSpan[] = [];
  collectDecodedViewRedactions(decodedView, depth + 1, budget, spans);
  if (budget.isExhausted()) return '';
  return applyRawSpans(raw, spans);
}

function isEncodedCandidateBoundary(raw: string, pos: number): boolean {
  if (pos === 0) return true;
  const prev = raw[pos - 1]!;
  return !/[a-zA-Z0-9%.]/.test(prev);
}

function prefixCleanableCandidate(text: string, budget: ScanBudget): boolean {
  const lower = text.toLowerCase();
  if (
    lower.startsWith('http://') ||
    lower.startsWith('https://') ||
    lower.startsWith('http:/') ||
    lower.startsWith('https:/') ||
    text.startsWith('//')
  ) {
    return true;
  }
  const rest = text.startsWith('/') ? text.slice(1) : text;
  const match = rest.match(/[/?#\\\s"'<>`|]/);
  const end = match ? (match.index ?? 0) : rest.length;
  if (end === 0) return false;
  const authority = rest.slice(0, end);
  if (authority.includes('%')) return false;
  return classifyHost(extractHostRaw(authority), budget) === 'xhs';
}

function decodedPrefixCleanable(raw: string, start: number, budget: ScanBudget): boolean {
  let current = raw.slice(start, start + 512);
  for (;;) {
    if (prefixCleanableCandidate(current, budget)) return true;
    const mapped = mapHostUnicode(current);
    const entities = decodeHtmlEntitiesLite(mapped);
    const next = percentDecodeOnce(entities);
    if (!budget.charge(current.length + next.length, 1)) return true;
    if (next === current) break;
    current = next;
  }
  return false;
}

function isPercentMarkerChar(ch: string): boolean {
  return ch === '%' || ch === String.fromCharCode(0xff05) || ch === String.fromCharCode(0xfe6a);
}

function scrubEncodedCandidatesTop(
  raw: string,
  depth: number,
  budget: ScanBudget,
): string {
  if (
    raw.length < 5 ||
    (!raw.includes('%') &&
      !raw.includes(String.fromCharCode(0xff05)) &&
      !raw.includes(String.fromCharCode(0xfe6a))) ||
    depth > MAX_SCAN_DEPTH
  ) {
    return raw;
  }
  let out = '';
  let changed = false;
  let cursor = 0;
  let i = 0;
  let failedPrefixStart: number | null = null;
  while (i < raw.length) {
    if (
      !isPercentMarkerChar(raw[i]!) ||
      i + 2 >= raw.length ||
      hexNibble(raw.charCodeAt(i + 1)) === null ||
      hexNibble(raw.charCodeAt(i + 2)) === null
    ) {
      i += 1;
      continue;
    }
    let start = i;
    if (!isEncodedCandidateBoundary(raw, i)) {
      let j = i;
      while (j > 0 && /[a-zA-Z0-9._%-]/.test(raw[j - 1]!)) j -= 1;
      if (j === i) {
        i += 1;
        continue;
      }
      if (j > 0 && /[a-zA-Z0-9._%-]/.test(raw[j - 1]!)) {
        i += 1;
        continue;
      }
      if (failedPrefixStart === j || !decodedPrefixCleanable(raw, j, budget)) {
        failedPrefixStart = j;
        i += 1;
        continue;
      }
      start = j;
    }
    const [suffixStart, rawEnd] = scanUrlEnd(
      raw,
      start,
      quoteTerminatorBefore(raw, start),
      budget,
    );
    if (suffixStart <= start) {
      i += 1;
      continue;
    }
    const candidate = raw.slice(start, suffixStart);
    const suffix = raw.slice(suffixStart, rawEnd);
    const splitOuter = start > 0 && raw[start - 1] === '=';
    if (splitOuter && !decodedPrefixCleanable(raw, start, budget)) {
      failedPrefixStart = start;
      i = Math.max(i + 1, suffixStart);
      continue;
    }
    const value = splitOuter
      ? cleanTopEncodedCandidate(candidate, depth + 1, budget)
      : cleanCandidateWithLayers(candidate, depth + 1, budget);
    if (value !== null && value !== candidate) {
      if (!changed) changed = true;
      out += raw.slice(cursor, start) + value + suffix;
      cursor = rawEnd;
      i = rawEnd;
      continue;
    }
    failedPrefixStart = start;
    i = Math.max(i + 1, suffixStart);
  }
  if (!changed) return raw;
  out += raw.slice(cursor);
  return out;
}

function scrubBareXhsFailClosedChunks(
  raw: string,
  depth: number,
  budget: ScanBudget,
): string {
  let out = '';
  for (const part of raw.split(/(\s+)/)) {
    if (!part) continue;
    if (/^\s+$/.test(part)) {
      out += part;
      continue;
    }
    const normalized = normalizeDetectionView(rootView(part), budget);
    if (normalized.complete) {
      out += scrubBareXhsHostsTop(part, depth, budget);
    }
  }
  return out;
}

function scrubBareXhsHostsTop(
  raw: string,
  depth: number,
  budget: ScanBudget,
): string {
  if (raw.length < 25 || depth > MAX_SCAN_DEPTH) return raw;
  let scan = raw;
  let view: LayerView | null = null;
  if (!isAsciiString(raw) || raw.includes('&')) {
    const normalized = normalizeDetectionView(rootView(raw), budget);
    if (!normalized.complete) return scrubBareXhsFailClosedChunks(raw, depth, budget);
    view = normalized.view;
    scan = view.text;
  }
  const prefix = 'xiaohongshu';
  const lower = scan.toLowerCase();
  const resumeIndex = (rawPos: number): number => {
    if (!view) return rawPos;
    const index = view.map.findIndex((span) => span.start >= rawPos);
    return index < 0 ? view.map.length : index;
  };
  let out = '';
  let changed = false;
  let cursor = 0;
  let i = 0;
  while (i + prefix.length <= lower.length) {
    if (!lower.startsWith(prefix, i)) {
      i += 1;
      continue;
    }
    let hostEnd = i + prefix.length;
    const dotStart = hostEnd;
    while (hostEnd < scan.length && scan[hostEnd] === '.') hostEnd += 1;
    if (
      hostEnd === dotStart ||
      hostEnd + 3 > scan.length ||
      lower.slice(hostEnd, hostEnd + 3) !== 'com'
    ) {
      i += prefix.length;
      continue;
    }
    hostEnd += 3;
    while (hostEnd < scan.length && scan[hostEnd] === '.') hostEnd += 1;
    let hostStart = i;
    while (hostStart > 0) {
      const prev = scan[hostStart - 1]!;
      if (/[a-zA-Z0-9._%-]/.test(prev)) {
        if (
          prev === '.' &&
          view &&
          (() => {
            const span = view.map[hostStart - 1];
            return (
              !!span &&
              /[。．｡]/.test(raw.slice(span.start, span.end))
            );
          })()
        ) {
          break;
        }
        hostStart -= 1;
        continue;
      }
      if (prev === '/' && view?.map[hostStart - 1]?.syntheticSlash) {
        hostStart -= 1;
        continue;
      }
      break;
    }
    const hostHasSyntheticSlash =
      !!view &&
      Array.from(view.map.slice(hostStart, Math.min(hostEnd, view.map.length))).some(
        (span) => !!span.syntheticSlash,
      );
    const rawHostStart = view ? (view.map[hostStart]?.start ?? raw.length) : hostStart;
    if (rawHostStart >= raw.length) {
      i += prefix.length;
      continue;
    }
    const rawPrev = rawHostStart > 0 ? raw[rawHostStart - 1]! : '';
    const rawPrevEncodedSep =
      rawHostStart > 0 &&
      (raw.charCodeAt(rawHostStart - 1) >= 0x80 || rawPrev === ';' || rawPrev === '%');
    let allowEncodedSchemePrefix = false;
    if (
      hostStart >= 2 &&
      scan[hostStart - 1] === '/' &&
      scan[hostStart - 2] === '/'
    ) {
      const pairStart = hostStart - 2;
      let schemeStart = pairStart;
      let schemeOk = false;
      if (pairStart > 0 && scan[pairStart - 1] === ':') {
        const schemeEnd = pairStart - 1;
        let p = schemeEnd;
        while (p > 0 && /[a-zA-Z0-9+.-]/.test(scan[p - 1]!)) p -= 1;
        if (p < schemeEnd && validStructuralScheme(scan.slice(p, schemeEnd))) {
          schemeStart = p;
          schemeOk = true;
        }
      }
      if (
        !schemeOk &&
        (pairStart === 0 || !/[a-zA-Z0-9._%-]/.test(scan[pairStart - 1] ?? ''))
      ) {
        schemeStart = pairStart;
        schemeOk = true;
      }
      if (schemeOk && view) {
        const rawPrefixStart = view.map[schemeStart]?.start ?? raw.length;
        allowEncodedSchemePrefix =
          raw.slice(rawPrefixStart, rawHostStart) !== scan.slice(schemeStart, hostStart);
      }
    }
    const rawPrevContinuation =
      rawHostStart > 0 && /[a-zA-Z0-9._%-]/.test(raw[rawHostStart - 1]!);
    const prevSyntheticSlash =
      !!view && hostStart > 0 && !!view.map[hostStart - 1]?.syntheticSlash;
    const prevSentenceDot =
      hostStart > 0 &&
      scan[hostStart - 1] === '.' &&
      !!view &&
      (() => {
        const span = view.map[hostStart - 1];
        return (
          !!span &&
          /[。．｡]/.test(raw.slice(span.start, span.end))
        );
      })();
    if (hostStart > 0) {
      const prev = scan[hostStart - 1]!;
      const blocked =
        rawPrevContinuation ||
        (/[a-zA-Z0-9._%-]/.test(prev) && !(prev === '.' && prevSentenceDot)) ||
        (('/:').includes(prev) &&
          !rawPrevEncodedSep &&
          !allowEncodedSchemePrefix &&
          !prevSyntheticSlash &&
          !(hostHasSyntheticSlash && prev === '/'));
      if (blocked) {
        i += prefix.length;
        continue;
      }
    }
    if (hostEnd < scan.length && scan[hostEnd] === ':') {
      let portEnd = hostEnd + 1;
      while (portEnd < scan.length && /[0-9]/.test(scan[portEnd]!)) portEnd += 1;
      if (portEnd > hostEnd + 1) hostEnd = portEnd;
    }
    const host = scan.slice(hostStart, hostEnd);
    const hostClass = classifyHost(extractHostRaw(host), budget);
    if (hostClass === 'other') {
      i += prefix.length;
      continue;
    }
    if (hostEnd >= scan.length || !'/?#'.includes(scan[hostEnd]!)) {
      i += prefix.length;
      continue;
    }
    const [suffixStart, rawEnd] = scanUrlEnd(
      raw,
      rawHostStart,
      quoteTerminatorBefore(raw, rawHostStart),
      budget,
    );
    if (suffixStart <= rawHostStart) {
      i += prefix.length;
      continue;
    }
    const candidate = raw.slice(rawHostStart, suffixStart);
    const suffix = raw.slice(suffixStart, rawEnd);
    const withScheme = `https://${candidate}`;
    const cleaned = cleanCandidateWithLayers(withScheme, depth + 1, budget);
    if (cleaned === null) {
      i = Math.max(i + prefix.length, resumeIndex(suffixStart));
      continue;
    }
    const bareCleaned = cleaned.startsWith('https://')
      ? cleaned.slice('https://'.length)
      : cleaned.startsWith('http://')
        ? cleaned.slice('http://'.length)
        : cleaned;
    if (bareCleaned !== candidate) {
      if (!changed) changed = true;
      out += raw.slice(cursor, rawHostStart) + bareCleaned + suffix;
      cursor = rawEnd;
      i = resumeIndex(rawEnd);
      continue;
    }
    i = Math.max(i + prefix.length, resumeIndex(suffixStart));
  }
  if (!changed) return raw;
  out += raw.slice(cursor);
  return out;
}

function candidateParsesAsUrl(rawCandidate: string): boolean {
  const decoded = decodeHtmlEntitiesLite(rawCandidate);
  const lower = decoded.toLowerCase();
  if (
    decoded.startsWith('//') ||
    lower.startsWith('http://') ||
    lower.startsWith('https://') ||
    lower.startsWith('http:/') ||
    lower.startsWith('https:/') ||
    lower.startsWith('http%3a//') ||
    lower.startsWith('https%3a//')
  ) {
    return true;
  }
  let current = decoded;
  for (let i = 0; i < 12; i += 1) {
    const next = percentDecodeOnce(current);
    if (next === current) break;
    current = next;
    const lowerCurrent = current.toLowerCase();
    if (lowerCurrent.startsWith('http://') || lowerCurrent.startsWith('https://')) return true;
  }
  return false;
}

function cleanCandidateWithLayers(
  candidateRaw: string,
  depth: number,
  budget: ScanBudget,
): string | null {
  if (!candidateRaw.trim() || depth > MAX_SCAN_DEPTH) return null;
  if (budget.isExhausted()) return '';
  if (
    candidateRaw.length >= 4096 &&
    isFullyPercentEncodedAscii(candidateRaw)
  ) {
    const fast = cleanFullyPercentEncodedCandidate(candidateRaw, depth, budget);
    if (fast !== null) return fast;
  }
  const normalized = normalizeStructureView(rootView(candidateRaw), budget);
  if (!normalized.complete || budget.isExhausted()) return '';
  const spans = cleanViewCandidate(normalized.view, depth + 1, true, budget);
  if (budget.isExhausted()) return '';
  if (!spans || !spans.length) return null;
  const out = applyRawSpans(candidateRaw, spans);
  return out !== candidateRaw ? out : null;
}

function findNextHttp(lower: string, from: number): number | null {
  let pos = from;
  while (pos < lower.length) {
    const index = lower.indexOf('http', pos);
    if (index < 0) return null;
    const prevOk =
      index === 0 || !/[a-z0-9]/.test(lower[index - 1]!);
    let schemeEnd = index + 4;
    if (lower[schemeEnd] === 's') schemeEnd += 1;
    const nextCh = lower[schemeEnd] ?? '';
    const nextOk = !nextCh || !/[a-z0-9]/.test(nextCh);
    if (prevOk && nextOk) return index;
    pos = index + 1;
  }
  return null;
}

function schemeWordEnd(raw: string, start: number): number {
  let end = start + 4;
  if (raw[end] === 's') end += 1;
  return Math.min(end, raw.length);
}

function candidateStartBeforeSlashes(raw: string, slashPos: number): number | null {
  const before = raw.slice(0, slashPos);
  const lower = before.toLowerCase();
  for (const colon of ['&#x3a;', '&colon;', '&#58;', '&#x3a', '&#58', '%3a', ':']) {
    if (!lower.endsWith(colon)) continue;
    const schemeEnd = before.length - colon.length;
    for (const scheme of ['https', 'http']) {
      if (schemeEnd < scheme.length) continue;
      const start = schemeEnd - scheme.length;
      if (before.slice(start, schemeEnd).toLowerCase() !== scheme) continue;
      const prev = start === 0 ? '' : raw[start - 1]!;
      if (!prev || !/[a-zA-Z0-9]/.test(prev)) return start;
    }
  }
  if (slashPos === 0 || !/[a-zA-Z0-9._%-]/.test(raw[slashPos - 1]!)) return slashPos;
  return null;
}

type LayerView = { text: string; map: ByteSpan[] };

function rootView(raw: string): LayerView {
  const map: ByteSpan[] = [];
  for (let i = 0; i < raw.length; i += 1) map.push({ start: i, end: i + 1 });
  return { text: raw, map };
}

function composeLocalMap(local: ByteSpan[], parent: ByteSpan[]): ByteSpan[] {
  return local.map((span) => {
    const start = parent[span.start]?.start ?? 0;
    const end = span.end > span.start ? (parent[span.end - 1]?.end ?? start) : start;
    const parentSyntheticSlash = !!parent[span.start]?.syntheticSlash;
    return span.syntheticSlash || parentSyntheticSlash
      ? { start, end, syntheticSlash: true }
      : { start, end };
  });
}

function viewSlice(view: LayerView, start: number, end: number): LayerView {
  const s = Math.max(0, Math.min(view.text.length, start));
  const e = Math.max(s, Math.min(view.text.length, end));
  if (s === e) return { text: '', map: [] };
  return { text: view.text.slice(s, e), map: view.map.slice(s, e) };
}

function viewRawSpan(view: LayerView, start: number, end: number): ByteSpan | null {
  if (start >= end || end > view.map.length) return null;
  const a = view.map[start]!.start;
  const b = view.map[end - 1]!.end;
  return a < b ? { start: a, end: b } : null;
}

function viewEntityOnce(view: LayerView): LayerView | null {
  const decoded = decodeEntitiesOnceWithMap(view.text);
  if (!decoded) return null;
  return { text: decoded[0], map: composeLocalMap(decoded[1], view.map) };
}

function viewNfkc(view: LayerView): LayerView {
  if (isAsciiString(view.text)) return view;
  const out: { text: string; map: ByteSpan[] } = { text: '', map: [] };
  for (let i = 0; i < view.text.length; ) {
    const code = view.text.codePointAt(i)!;
    const ch = String.fromCodePoint(code);
    const mapped = nfkcUrlChar(ch);
    const syntheticSlash = mapped.length > 1 && mapped.includes('/') && ch !== '/';
    const parentSyntheticSlash = !!view.map[i]?.syntheticSlash;
    const rawStart = view.map[i]?.start ?? 0;
    const rawEnd = view.map[i + ch.length - 1]?.end ?? rawStart;
    for (const mch of mapped) {
      pushMappedChar(
        out,
        mch,
        rawStart,
        rawEnd,
        mch === '/' && (syntheticSlash || parentSyntheticSlash),
      );
    }
    i += ch.length;
  }
  return out;
}

type NormalizeResult = { view: LayerView; complete: boolean };

function normalizeStructureView(
  view: LayerView,
  budget: ScanBudget,
): NormalizeResult {
  if (isAsciiString(view.text) && !view.text.includes('&')) {
    return { view, complete: true };
  }
  let current = view;
  for (;;) {
    const before = current.text;
    const mapped = viewNfkc(current);
    const entity = mapped.text.includes('&') ? viewEntityOnce(mapped) : null;
    const next = entity ?? mapped;
    if (!budget.charge(current.text.length + next.text.length, 1)) {
      return { view: current, complete: false };
    }
    if (next.text === before) return { view: next, complete: true };
    current = next;
  }
}

function normalizeDetectionView(
  view: LayerView,
  budget: ScanBudget,
): NormalizeResult {
  if (
    isAsciiString(view.text) &&
    !view.text.includes('&') &&
    !view.text.includes('%')
  ) {
    return { view, complete: true };
  }
  let current = view;
  for (;;) {
    const before = current.text;
    const mapped = viewNfkc(current);
    let next = mapped;
    if (next.text.includes('&')) {
      const entity = viewEntityOnce(next);
      if (entity) next = entity;
    }
    if (next.text.includes('%')) {
      const percent = viewPercentChild(next);
      if (percent) next = percent;
    }
    if (!budget.charge(current.text.length + next.text.length, 1)) {
      return { view: current, complete: false };
    }
    if (next.text === before) return { view: next, complete: true };
    current = next;
  }
}

function viewPercentChild(view: LayerView): LayerView | null {
  if (!view.text.includes('%')) return null;
  const decoded = decodePercentOnceWithMap(view.text);
  if (!decoded || decoded[0] === view.text) return null;
  return { text: decoded[0], map: composeLocalMap(decoded[1], view.map) };
}

function effectiveNestedMode(mode: ParamDropMode): ParamDropMode {
  return mode;
}

function encodedSyntaxNestedMode(mode: ParamDropMode, xhsContext: boolean): ParamDropMode {
  if (mode === 'none' && xhsContext) return 'sensitive';
  return mode;
}

function isFullyPercentEncodedAscii(input: string): boolean {
  if (input.length < 3 || input.length % 3 !== 0) return false;
  for (let i = 0; i < input.length; i += 3) {
    if (
      input[i] !== '%' ||
      hexNibble(input.charCodeAt(i + 1)) === null ||
      hexNibble(input.charCodeAt(i + 2)) === null
    ) {
      return false;
    }
  }
  return true;
}

function decodeFullyPercentAscii(input: string): string | null {
  if (input.length % 3 !== 0) return null;
  const bytes = new Uint8Array(input.length / 3);
  for (let i = 0, k = 0; i < input.length; i += 3, k += 1) {
    if (input[i] !== '%') return null;
    const high = hexNibble(input.charCodeAt(i + 1));
    const low = hexNibble(input.charCodeAt(i + 2));
    if (high === null || low === null) return null;
    bytes[k] = (high << 4) | low;
  }
  try {
    return new TextDecoder('utf-8', { fatal: true }).decode(bytes);
  } catch {
    return null;
  }
}

function cleanFullyPercentEncodedCandidate(
  raw: string,
  depth: number,
  budget: ScanBudget,
): string | null {
  if (depth > MAX_SCAN_DEPTH || !isFullyPercentEncodedAscii(raw)) return null;
  if (budget.isExhausted()) return '';
  let layers = 0;
  let current = raw;
  while (isFullyPercentEncodedAscii(current)) {
    if (!budget.charge(current.length, 1)) return '';
    const next = decodeFullyPercentAscii(current);
    if (next === null) return '';
    if (next === current) break;
    current = next;
    layers += 1;
  }
  if (layers === 0) return null;
  // 快速路径按 UTF-16 索引 *3 回映原始 %XX；解码后含非 ASCII（如全角 host）时
  // 一个字符会对应多个 %XX，必须退回带字节映射的常规路径，避免偏移错位。
  if (!isAsciiString(current)) return null;
  const leaf = normalizeStructureView(rootView(current), budget);
  if (!leaf.complete || budget.isExhausted()) return '';
  const leafSpans = scanEmbeddedUrlsInView(leaf.view, depth + 1, budget);
  if (budget.isExhausted()) return '';
  if (!leafSpans.length) return null;
  let mapped = leafSpans;
  for (let k = 0; k < layers; k += 1) {
    const next: ByteSpan[] = [];
    for (const span of mapped) {
      if (span.start < span.end) {
        const start = span.start * 3;
        const end = span.end * 3;
        if (!Number.isSafeInteger(start) || !Number.isSafeInteger(end)) return '';
        next.push({ start, end });
      }
    }
    mapped = next;
  }
  const out = applyRawSpans(raw, mapped);
  return out !== raw ? out : null;
}

function validStructuralScheme(scheme: string): boolean {
  return /^[a-zA-Z][a-zA-Z0-9+.-]{0,31}$/.test(scheme);
}

function findEmbeddedUrlStart(text: string, from: number): [number, boolean] | null {
  const lower = text.toLowerCase();
  for (let i = from; i < text.length; i += 1) {
    const prev = i > 0 ? text[i - 1]! : '';
    if (!/[a-zA-Z0-9]/.test(prev)) {
      for (const scheme of ['https://', 'http://', 'https:/', 'http:/']) {
        if (lower.startsWith(scheme, i)) return [i, false];
      }
    }
    if (text.startsWith('//', i)) {
      if (!/[a-zA-Z0-9._%-]/.test(prev) && prev !== String.fromCharCode(92)) {
        let schemeStart = i;
        while (schemeStart > 0 && /[a-zA-Z0-9+.-]/.test(text[schemeStart - 1]!)) schemeStart -= 1;
        if (
          schemeStart > 0 &&
          text[schemeStart - 1] === ':' &&
          validStructuralScheme(text.slice(schemeStart, i))
        ) {
          return [schemeStart, false];
        }
        return [i, false];
      }
    }
    if (lower.startsWith('xiaohongshu.com', i)) {
      let hostStart = i;
      while (hostStart > 0 && /[a-zA-Z0-9._%-]/.test(text[hostStart - 1]!)) hostStart -= 1;
      if (hostStart === 0 || !/[a-zA-Z0-9._%@-]/.test(text[hostStart - 1]!)) {
        return [hostStart, true];
      }
    }
  }
  return null;
}

function findEmbeddedUrlStartForView(
  view: LayerView,
  from: number,
): [number, boolean] | null {
  const found = findEmbeddedUrlStart(view.text, from);
  if (!found) return null;
  let [start, bare] = found;
  if (bare) {
    while (start > 0) {
      const prev = start - 1;
      const ch = view.text[prev]!;
      if (/[a-zA-Z0-9._%-]/.test(ch)) {
        start -= 1;
        continue;
      }
      if (ch === '/' && view.map[prev]?.syntheticSlash) {
        start -= 1;
        continue;
      }
      break;
    }
  }
  return [start, bare];
}

function scanEmbeddedUrlsInView(
  view: LayerView,
  depth: number,
  budget: ScanBudget,
): ByteSpan[] {
  if (depth > MAX_SCAN_DEPTH || !view.text || budget.isExhausted()) return [];
  if (!budget.charge(view.text.length, 1)) return [];
  const spans: ByteSpan[] = [];
  let cursor = 0;
  while (cursor < view.text.length) {
    const found = findEmbeddedUrlStartForView(view, cursor);
    if (!found) break;
    const [start, bare] = found;
    if (start >= view.text.length) break;
    const [suffixStart, rawEnd] = scanUrlEnd(
      view.text,
      start,
      quoteTerminatorBefore(view.text, start),
      budget,
    );
    if (suffixStart <= start) {
      cursor = start + 1;
      continue;
    }
    const candidate = viewSlice(view, start, suffixStart);
    const cleaned = cleanViewCandidate(candidate, depth + 1, bare, budget);
    if (cleaned) spans.push(...cleaned);
    if (budget.isExhausted()) break;
    cursor = Math.max(start + 1, rawEnd);
  }
  return spans;
}

function cleanSmallValueView(
  view: LayerView,
  mode: ParamDropMode,
  depth: number,
  budget: ScanBudget,
): ByteSpan[] {
  if (depth > MAX_SCAN_DEPTH || !view.text) return [];
  const failClosed = (): ByteSpan[] => {
    const span = viewRawSpan(view, 0, view.text.length);
    return span ? [span] : [];
  };
  if (budget.isExhausted()) return failClosed();
  let current = view;
  const spans: ByteSpan[] = [];
  for (;;) {
    const normalized = normalizeStructureView(current, budget);
    if (!normalized.complete || budget.isExhausted()) return failClosed();
    current = normalized.view;
    if (!budget.charge(current.text.length, 1)) return failClosed();
    spans.push(...scanEmbeddedUrlsInView(current, depth, budget));
    if (budget.isExhausted()) return failClosed();
    const leading = current.text.length - current.text.trimStart().length;
    const embeddedStart = findEmbeddedUrlStartForView(current, 0);
    const startsWithUrl = embeddedStart !== null && embeddedStart[0] === leading;
    if (!startsWithUrl) {
      const [syntax] = cleanValueSyntaxView(
        current,
        mode,
        depth + 1,
        false,
        budget,
      );
      spans.push(...syntax);
    }
    if (budget.isExhausted()) return failClosed();
    const child = viewPercentChild(current);
    if (!child) return spans;
    current = child;
  }
}

function cleanParamsView(
  view: LayerView,
  mode: ParamDropMode,
  depth: number,
  allowPercentDescend: boolean,
  budget: ScanBudget,
): [ByteSpan[], boolean] {
  if (depth > MAX_SCAN_DEPTH || !view.text) return [[], false];
  if (budget.isExhausted()) return [[], true];
  const text = view.text;
  const tokens: { start: number; end: number; sep: number | null }[] = [];
  let tokenStart = 0;
  let pendingSep: number | null = null;
  for (let i = 0; i < text.length; ) {
    const ch = text[i]!;
    if (
      mode !== 'none' &&
      i > tokenStart &&
      (ch === 'x' || ch === 'X') &&
      text[i - 1] !== '?' &&
      text[i - 1] !== '#' &&
      /[.!)(,。！），]/.test(text.slice(tokenStart, i)) &&
      tailStartsXsecParam(text.slice(i))
    ) {
      tokens.push({ start: tokenStart, end: i, sep: pendingSep });
      pendingSep = null;
      tokenStart = i;
    }
    if (ch === '&' || ch === ';') {
      if (i > tokenStart) {
        tokens.push({ start: tokenStart, end: i, sep: pendingSep });
        pendingSep = null;
      }
      pendingSep = i;
      tokenStart = i + 1;
      i += 1;
      continue;
    }
    if (
      (ch === ':' || ch === '：' || ch === ',') &&
      tailStartsXsecParam(text.slice(i + 1))
    ) {
      if (i > tokenStart) {
        tokens.push({ start: tokenStart, end: i, sep: pendingSep });
      }
      pendingSep = null;
      tokenStart = i + 1;
      i += 1;
      continue;
    }
    if (ch === ' ' || ch === '	') {
      let j = i + 1;
      while (j < text.length && (text[j] === ' ' || text[j] === '	')) j += 1;
      if (j < text.length && tailStartsXsecParam(text.slice(j))) {
        if (i > tokenStart) {
          tokens.push({ start: tokenStart, end: i, sep: pendingSep });
        }
        pendingSep = null;
        tokenStart = j;
        i = j;
        continue;
      }
    }
    if (isFullwidthUrlPunct(ch)) {
      if (i > tokenStart) {
        tokens.push({ start: tokenStart, end: i, sep: pendingSep });
      }
      pendingSep = null;
      tokenStart = i + 1;
      i += 1;
      continue;
    }
    i += 1;
  }
  if (tokenStart < text.length) {
    tokens.push({ start: tokenStart, end: text.length, sep: pendingSep });
  }
  if (!tokens.length) return [[], false];
  const dropped = tokens.map(() => false);
  const spans: ByteSpan[] = [];
  let anyKept = false;
  let queryHasXhs: boolean | null = null;
  for (let idx = 0; idx < tokens.length; idx += 1) {
    if (budget.isExhausted()) return [[], true];
    const { start: ts, end: te } = tokens[idx]!;
    const tokenText = text.slice(ts, te);
    const tokenView = viewSlice(view, ts, te);
    const eqRel = tokenText.indexOf('=');
    const keyHasPercent =
      eqRel >= 0
        ? tokenText.slice(0, eqRel).includes('%')
        : tokenText.includes('%');
    const deferPercentToken =
      !allowPercentDescend &&
      tokenText.includes('%') &&
      viewPercentChild(tokenView) !== null;
    let keyDecoded: string;
    let hasEq: boolean;
    if (eqRel >= 0) {
      const keyView = viewSlice(view, ts, ts + eqRel);
      if (!allowPercentDescend && keyHasPercent) {
        keyDecoded = keyView.text;
      } else {
        const decoded = decodeKeyForMatchBudgeted(keyView.text, budget);
        if (decoded === null) {
          if (!allowPercentDescend) {
            keyDecoded = keyView.text;
          } else {
            return [[], true];
          }
        } else {
          keyDecoded = decoded;
        }
      }
      hasEq = true;
    } else {
      let full: string;
      if (!allowPercentDescend && keyHasPercent) {
        full = tokenText;
      } else {
        const decoded = decodeKeyForMatchBudgeted(tokenText, budget);
        if (decoded === null) {
          if (!allowPercentDescend) {
            full = tokenText;
          } else {
            return [[], true];
          }
        } else {
          full = decoded;
        }
      }
      const eqFull = full.indexOf('=');
      if (eqFull >= 0) {
        keyDecoded = full.slice(0, eqFull);
        hasEq = true;
      } else {
        keyDecoded = full;
        hasEq = false;
      }
    }
    const isXsec = isSensitiveXsecParam(keyDecoded);
    const shouldDrop =
      mode !== 'none' &&
      shouldDropParamKey(keyDecoded, mode) &&
      !(isXsec && !hasEq);
    if (shouldDrop) {
      dropped[idx] = true;
      continue;
    }
    if (mode !== 'none' && hasEq) {
      const slashIdx = keyDecoded.lastIndexOf('/');
      if (slashIdx >= 0) {
        const keyTail = keyDecoded.slice(slashIdx + 1);
        if (shouldDropParamKey(keyTail, mode)) {
          const keyEndRel =
            eqRel >= 0 ? Math.min(eqRel, tokenText.length) : tokenText.length;
          const rawSlash = tokenText.slice(0, keyEndRel).lastIndexOf('/');
          if (rawSlash >= 0) {
            const span = viewRawSpan(view, ts + rawSlash + 1, te);
            if (span) spans.push(span);
            anyKept = true;
            continue;
          }
        }
      }
    }
    anyKept = true;
    if (deferPercentToken) continue;
    const qmark = tokenText.indexOf('?');
    const hash = tokenText.indexOf('#');
    const syntaxBeforeEq = (pos: number) => pos >= 0 && (eqRel < 0 || pos < eqRel);
    const starts = findEmbeddedUrlStartForView(tokenView, 0);
    const startsWithUrl = starts !== null && starts[0] === 0;
    if (startsWithUrl) {
      spans.push(
        ...cleanSmallValueView(
          tokenView,
          effectiveNestedMode(mode),
          depth + 1,
          budget,
        ),
      );
    } else if (syntaxBeforeEq(qmark) || syntaxBeforeEq(hash)) {
      spans.push(
        ...cleanValueSyntaxView(
          tokenView,
          effectiveNestedMode(mode),
          depth + 1,
          allowPercentDescend,
          budget,
        )[0],
      );
    } else if (eqRel >= 0) {
      const valueView = viewSlice(view, ts + eqRel + 1, te);
      spans.push(
        ...cleanSmallValueView(
          valueView,
          effectiveNestedMode(mode),
          depth + 1,
          budget,
        ),
      );
    } else if (allowPercentDescend && tokenText.includes('%')) {
      const child = viewPercentChild(tokenView);
      if (child) {
        const childNorm = normalizeStructureView(child, budget);
        if (!childNorm.complete || budget.isExhausted()) return [[], true];
        let xhsContext = false;
        if (mode === 'none') {
          if (queryHasXhs === null) {
            queryHasXhs = textMentionsXhsUrlBudgeted(view.text, budget);
          }
          xhsContext = queryHasXhs;
        }
        const nestedMode = encodedSyntaxNestedMode(mode, xhsContext);
        spans.push(
          ...cleanSmallValueView(
            childNorm.view,
            nestedMode,
            depth + 1,
            budget,
          ),
        );
      }
    }
    if (budget.isExhausted()) return [[], true];
  }
  if (budget.isExhausted()) return [[], true];
  if (!anyKept) return [spans, true];
  let idx = 0;
  while (idx < tokens.length) {
    if (!dropped[idx]) {
      idx += 1;
      continue;
    }
    const runStart = idx;
    while (idx < tokens.length && dropped[idx]) idx += 1;
    const runEnd = idx;
    if (runStart === 0) {
      if (runEnd < tokens.length) {
        const span = viewRawSpan(view, tokens[runStart]!.start, tokens[runEnd]!.start);
        if (span) spans.push(span);
      }
    } else {
      const first = tokens[runStart]!;
      const last = tokens[runEnd - 1]!;
      const span = viewRawSpan(view, first.sep ?? first.start, last.end);
      if (span) spans.push(span);
    }
  }
  return [spans, false];
}

function cleanFragmentAtLayer(
  view: LayerView,
  mode: ParamDropMode,
  depth: number,
  budget: ScanBudget,
): [ByteSpan[], boolean] {
  if (depth > MAX_SCAN_DEPTH || !view.text) return [[], true];
  if (budget.isExhausted()) return [[], true];
  const qpos = view.text.indexOf('?');
  if (qpos >= 0) {
    const head = viewSlice(view, 0, qpos);
    const query = viewSlice(view, qpos + 1, view.text.length);
    const [spans, headAll] = cleanParamsView(head, mode, depth + 1, false, budget);
    const [querySpans, queryAll] = cleanParamsView(
      query,
      mode,
      depth + 1,
      false,
      budget,
    );
    spans.push(...querySpans);
    if (headAll && head.text) {
      const span = viewRawSpan(view, 0, qpos);
      if (span) spans.push(span);
    }
    if (queryAll && query.text) {
      const span = viewRawSpan(view, qpos, view.text.length);
      if (span) spans.push(span);
    }
    const headRemoved = !head.text || headAll;
    const queryRemoved = !query.text || queryAll;
    return [spans, headRemoved && queryRemoved];
  }
  return cleanParamsView(view, mode, depth + 1, false, budget);
}

function cleanFragmentValueView(
  view: LayerView,
  mode: ParamDropMode,
  depth: number,
  budget: ScanBudget,
): [ByteSpan[], boolean] {
  if (depth > MAX_SCAN_DEPTH || !view.text) return [[], true];
  const failClosed = (): [ByteSpan[], boolean] => {
    const span = viewRawSpan(view, 0, view.text.length);
    return [span ? [span] : [], true];
  };
  if (budget.isExhausted()) return failClosed();
  const normalized = normalizeStructureView(view, budget);
  if (!normalized.complete || budget.isExhausted()) return failClosed();
  const [spans, allRemoved] = cleanFragmentAtLayer(
    normalized.view,
    mode,
    depth,
    budget,
  );
  let current = normalized.view;
  for (;;) {
    if (budget.isExhausted()) return failClosed();
    const child = viewPercentChild(current);
    if (!child) return [spans, allRemoved];
    const childNorm = normalizeStructureView(child, budget);
    if (!childNorm.complete || budget.isExhausted()) return failClosed();
    current = childNorm.view;
    if (!budget.charge(current.text.length, 1)) return failClosed();
    const [nested, nestedAll] = cleanFragmentAtLayer(
      current,
      effectiveNestedMode(mode),
      depth,
      budget,
    );
    spans.push(...nested);
    if (nestedAll) return [spans, true];
  }
}

function cleanValueSyntaxView(
  view: LayerView,
  mode: ParamDropMode,
  depth: number,
  allowPercentDescend: boolean,
  budget: ScanBudget,
): [ByteSpan[], boolean] {
  if (depth > MAX_SCAN_DEPTH || !view.text) return [[], true];
  if (budget.isExhausted()) return [[], true];
  const text = view.text;
  const hashPos = text.indexOf('#');
  const beforeFragEnd = hashPos >= 0 ? hashPos : text.length;
  const queryPos = text.slice(0, beforeFragEnd).indexOf('?');
  const qpos = queryPos >= 0 ? queryPos : -1;
  const headEnd = qpos >= 0 ? qpos : beforeFragEnd;
  const head = viewSlice(view, 0, headEnd);
  const spans: ByteSpan[] = [];
  const [headSpans, headAll] = cleanParamsView(
    head,
    mode,
    depth + 1,
    allowPercentDescend,
    budget,
  );
  spans.push(...headSpans);
  if (headAll && head.text) {
    const span = viewRawSpan(view, 0, headEnd);
    if (span) spans.push(span);
  }
  let queryRemoved = true;
  if (qpos >= 0) {
    const query = viewSlice(view, qpos + 1, beforeFragEnd);
    const [querySpans, queryAll] = cleanParamsView(
      query,
      mode,
      depth + 1,
      allowPercentDescend,
      budget,
    );
    spans.push(...querySpans);
    if (queryAll && query.text) {
      const span = viewRawSpan(view, qpos, beforeFragEnd);
      if (span) spans.push(span);
    }
    queryRemoved = !query.text || queryAll;
  }
  const headRemoved = !head.text || headAll;
  const beforeFragRemoved = headRemoved && queryRemoved;
  let fragmentRemoved = true;
  if (hashPos >= 0) {
    const fragment = viewSlice(view, hashPos + 1, text.length);
    if (fragment.text) {
      const [fragSpans, fragAll] = cleanFragmentValueView(
        fragment,
        mode,
        depth + 1,
        budget,
      );
      spans.push(...fragSpans);
      if (fragAll) {
        const span = viewRawSpan(view, hashPos, text.length);
        if (span) spans.push(span);
      }
      fragmentRemoved = fragAll;
    }
  }
  return [spans, beforeFragRemoved && (hashPos < 0 || fragmentRemoved)];
}

function findStructuralDelimiter(
  view: LayerView,
  start: number,
  end: number,
  delims: Set<string>,
): number | null {
  const stop = Math.max(start, Math.min(view.text.length, end));
  for (let i = start; i < stop; i += 1) {
    const ch = view.text[i]!;
    if (!delims.has(ch)) continue;
    if (ch === '/' && view.map[i]?.syntheticSlash) continue;
    return i;
  }
  return null;
}

function textWithoutSyntheticSlash(view: LayerView, start: number, end: number): string {
  const stop = Math.max(start, Math.min(view.text.length, end));
  let out = '';
  for (let i = start; i < stop; i += 1) {
    const ch = view.text[i]!;
    if (ch === '/' && view.map[i]?.syntheticSlash) continue;
    out += ch;
  }
  return out;
}

function textHasEmbeddedUrlMarker(text: string): boolean {
  const lower = text.toLowerCase();
  return (
    lower.includes('http://') ||
    lower.includes('https://') ||
    lower.includes('http:/') ||
    lower.includes('https:/') ||
    lower.includes('www.') ||
    lower.includes('//')
  );
}

function parseUrlView(
  view: LayerView,
  depth: number,
  allowBare: boolean,
  budget: ScanBudget,
): ByteSpan[] | null {
  if (depth > MAX_SCAN_DEPTH || !view.text || budget.isExhausted()) return null;
  const text = view.text;
  const lower = text.toLowerCase();
  let restStart: number;
  let isBare = false;
  let isSingle = false;
  if (lower.startsWith('https://')) restStart = 8;
  else if (lower.startsWith('http://')) restStart = 7;
  else if (lower.startsWith('https:/')) restStart = 7;
  else if (lower.startsWith('http:/')) restStart = 6;
  else if (lower.startsWith('//')) restStart = 2;
  else if (text.startsWith('/')) {
    restStart = 1;
    isSingle = true;
  } else if (lower.includes('://')) {
    const pos = lower.indexOf('://');
    if (pos > 0 && validStructuralScheme(lower.slice(0, pos))) restStart = pos + 3;
    else if (allowBare) {
      restStart = 0;
      isBare = true;
    } else return null;
  } else if (lower.includes(':/')) {
    const pos = lower.indexOf(':/');
    if (pos > 0 && validStructuralScheme(lower.slice(0, pos))) restStart = pos + 2;
    else if (allowBare) {
      restStart = 0;
      isBare = true;
    } else return null;
  } else if (allowBare) {
    restStart = 0;
    isBare = true;
  } else return null;
  while (text[restStart] === '/') restStart += 1;
  const authorityEnd =
    findStructuralDelimiter(
      view,
      restStart,
      text.length,
      new Set(['/', '?', '#', String.fromCharCode(92)]),
    ) ?? text.length;
  if (authorityEnd <= restStart) return null;
  const authority = textWithoutSyntheticSlash(view, restStart, authorityEnd);
  if (isBare && authority.includes('%')) return null;
  const hostClass = classifyHostBudgeted(extractHostRaw(authority), budget);
  if (budget.isExhausted()) return null;
  if ((isBare || isSingle) && hostClass !== 'xhs') return null;
  const fragRel = text.slice(authorityEnd).indexOf('#');
  const fragPos = fragRel >= 0 ? authorityEnd + fragRel : -1;
  const beforeFragEnd = fragPos >= 0 ? fragPos : text.length;
  const queryRel = text.slice(authorityEnd, beforeFragEnd).indexOf('?');
  const queryPos = queryRel >= 0 ? authorityEnd + queryRel : -1;
  const pathEnd = queryPos >= 0 ? queryPos : beforeFragEnd;
  const pathView = viewSlice(view, authorityEnd, pathEnd);
  const isXhs = hostClass === 'xhs';
  const pathMentions =
    !!pathView.text &&
    (textMentionsXhsUrlBudgeted(pathView.text, budget) ||
      textHasEmbeddedUrlMarker(pathView.text));
  if (budget.isExhausted()) return null;
  const queryMentions =
    queryPos >= 0 &&
    textHasEmbeddedUrlMarker(view.text.slice(queryPos + 1, beforeFragEnd));
  const pathMode: ParamDropMode = isXhs
    ? pathMentions
      ? 'sensitive'
      : 'tracking'
    : hostClass === 'uncertain'
      ? 'sensitive'
      : 'none';
  const queryMode: ParamDropMode = isXhs
    ? pathMentions || queryMentions
      ? 'sensitive'
      : 'tracking'
    : hostClass === 'uncertain'
      ? 'sensitive'
      : pathMentions
        ? 'sensitive'
        : 'none';
  const spans: ByteSpan[] = [];
  if (pathView.text) {
    spans.push(...cleanSmallValueView(pathView, pathMode, depth + 1, budget));
  }
  if (queryPos >= 0) {
    const queryView = viewSlice(view, queryPos + 1, beforeFragEnd);
    if (queryView.text) {
      const [querySpans, queryAll] = cleanParamsView(
        queryView,
        queryMode,
        depth + 1,
        true,
        budget,
      );
      spans.push(...querySpans);
      if (queryAll) {
        const span = viewRawSpan(view, queryPos, beforeFragEnd);
        if (span) spans.push(span);
      }
    }
  }
  if (fragPos >= 0) {
    const fragmentView = viewSlice(view, fragPos + 1, text.length);
    if (fragmentView.text) {
      const [fragSpans, fragAll] = cleanFragmentValueView(
        fragmentView,
        queryMode,
        depth + 1,
        budget,
      );
      spans.push(...fragSpans);
      if (fragAll) {
        const span = viewRawSpan(view, fragPos, text.length);
        if (span) spans.push(span);
      }
    }
  }
  if (budget.isExhausted()) return null;
  return spans;
}

function cleanViewCandidate(
  view: LayerView,
  depth: number,
  allowBare: boolean,
  budget: ScanBudget,
): ByteSpan[] | null {
  if (depth > MAX_SCAN_DEPTH || !view.text) return null;
  const failClosed = (): ByteSpan[] => {
    const span = viewRawSpan(view, 0, view.text.length);
    return span ? [span] : [];
  };
  if (budget.isExhausted()) return failClosed();
  let current = view;
  for (;;) {
    const normalized = normalizeStructureView(current, budget);
    if (!normalized.complete || budget.isExhausted()) return failClosed();
    current = normalized.view;
    if (!budget.charge(current.text.length, 1)) return failClosed();
    const spans = parseUrlView(current, depth, allowBare, budget);
    if (spans) {
      if (budget.isExhausted()) return failClosed();
      return spans;
    }
    if (budget.isExhausted()) return failClosed();
    const child = viewPercentChild(current);
    if (!child) return null;
    current = child;
  }
}

function cleanTopEncodedCandidate(
  candidate: string,
  depth: number,
  budget: ScanBudget,
): string | null {
  if (budget.isExhausted()) return '';
  const segments: [number, number][] = [];
  let segStart = 0;
  let i = 0;
  let hasSep = false;
  while (i < candidate.length) {
    if (candidate[i] === '&') {
      const entity = htmlEntityAt(candidate, i);
      if (entity) {
        const isSep =
          entity[0] === ';' || (entity[0] === '&' && candidate[i + entity[1]] !== '#');
        if (isSep) {
          hasSep = true;
          if (i > segStart) segments.push([segStart, i]);
          i += entity[1];
          segStart = i;
          continue;
        }
        i += entity[1];
        continue;
      }
    }
    if (candidate[i] === '&' || candidate[i] === ';') {
      hasSep = true;
      if (i > segStart) segments.push([segStart, i]);
      segStart = i + 1;
    }
    i += 1;
  }
  if (segStart < candidate.length) segments.push([segStart, candidate.length]);
  if (!hasSep) return cleanCandidateWithLayers(candidate, depth, budget);
  let out = '';
  let changed = false;
  let cursor = 0;
  for (const [start, end] of segments) {
    if (budget.isExhausted()) return '';
    if (start > cursor) out += candidate.slice(cursor, start);
    const segment = candidate.slice(start, end);
    let cleaned = cleanCandidateWithLayers(segment, depth, budget);
    if (cleaned === null) {
      const normalized = normalizeStructureView(rootView(segment), budget);
      if (!normalized.complete || budget.isExhausted()) {
        cleaned = '';
      } else {
        const spans = cleanSmallValueView(
          normalized.view,
          'none',
          depth + 1,
          budget,
        );
        if (budget.isExhausted()) {
          cleaned = '';
        } else if (spans.length) {
          const next = applyRawSpans(segment, spans);
          if (next !== segment) cleaned = next;
        }
      }
    }
    if (cleaned !== null) {
      changed = true;
      out += cleaned;
    } else out += segment;
    cursor = end;
  }
  if (cursor < candidate.length) out += candidate.slice(cursor);
  if (budget.isExhausted()) return '';
  return changed && out !== candidate ? out : null;
}

function scrubXhsUrlTextDepth(
  raw: string,
  depth: number,
  budget: ScanBudget,
): string {
  if (!raw || depth > MAX_SCAN_DEPTH) return raw;
  const lower = raw.toLowerCase();
  let out = '';
  let cursor = 0;
  while (cursor < raw.length) {
    const slashRel = lower.indexOf('//', cursor);
    const nextSlashes = slashRel >= 0 ? slashRel : null;
    const nextHttp = findNextHttp(lower, cursor);
    let next: number | null = null;
    if (nextHttp !== null && nextSlashes !== null) next = Math.min(nextHttp, nextSlashes);
    else next = nextHttp ?? nextSlashes;
    if (next === null) break;
    if (nextHttp === next) {
      const start = next;
      const schemeEnd = schemeWordEnd(raw, start);
      const after = lower.slice(schemeEnd);
      const plausible =
        after.startsWith(':') ||
        after.startsWith('&colon;') ||
        after.startsWith('&#58') ||
        after.startsWith('&#x3a') ||
        after.startsWith('%');
      if (!plausible) {
        out += raw.slice(cursor, schemeEnd);
        cursor = schemeEnd;
        continue;
      }
      const [suffixStart, rawEnd] = scanUrlEnd(
        raw,
        start,
        quoteTerminatorBefore(raw, start),
        budget,
      );
      const candidate = raw.slice(start, suffixStart);
      const suffix = raw.slice(suffixStart, rawEnd);
      const cleaned = cleanCandidateWithLayers(candidate, depth + 1, budget);
      if (cleaned !== null) {
        out += raw.slice(cursor, start) + cleaned + suffix;
        cursor = rawEnd;
        continue;
      }
      if (candidateParsesAsUrl(candidate)) {
        out += raw.slice(cursor, rawEnd);
        cursor = rawEnd;
        continue;
      }
      out += raw.slice(cursor, schemeEnd);
      cursor = schemeEnd;
      continue;
    }
    const slashPos = next;
    const start = candidateStartBeforeSlashes(raw, slashPos);
    if (start === null) {
      const advance = Math.min(slashPos + 1, raw.length);
      out += raw.slice(cursor, advance);
      cursor = advance;
      continue;
    }
    const [suffixStart, rawEnd] = scanUrlEnd(
      raw,
      start,
      quoteTerminatorBefore(raw, start),
      budget,
    );
    const candidate = raw.slice(start, suffixStart);
    const suffix = raw.slice(suffixStart, rawEnd);
    const cleaned = cleanCandidateWithLayers(candidate, depth + 1, budget);
    if (cleaned !== null) {
      out += raw.slice(cursor, start) + cleaned + suffix;
      cursor = rawEnd;
      continue;
    }
    if (candidateParsesAsUrl(candidate)) {
      out += raw.slice(cursor, rawEnd);
      cursor = rawEnd;
      continue;
    }
    const advance = Math.min(slashPos + 1, raw.length);
    out += raw.slice(cursor, advance);
    cursor = advance;
  }
  if (cursor < raw.length) out += raw.slice(cursor);
  return out;
}

/**
 * 扫描任意字符串中的小红书公开链接与嵌套 URL：覆盖协议相对、实体/百分号 scheme、
 * 尾点/百分号/Unicode host、路径/query/fragment 嵌套、多级编码、分号分隔与合法
 * query 字符；仅清洗 XHS/不确定 host 的敏感参数与嵌套 URL 中的敏感参数，保留
 * 非 XHS 合法参数、Markdown 强调与句末标点。
 */
function fallbackRegionLooksXhs(region: string): boolean {
  if (region.toLowerCase().includes('xiaohongshu')) return true;
  const tail = region.slice(-2048);
  if (!tail) return false;
  const decoded = decodeMatchFixpointBudgeted(
    tail,
    new ScanBudget(Math.max(tail.length, 64)),
  );
  return decoded !== null && decoded.toLowerCase().includes('xiaohongshu');
}

function fallbackDecodeKey(rawKey: string): string {
  const trimmed = rawKey.trim();
  if (trimmed.length > 512) return trimmed;
  const decoded = decodeKeyForMatchBudgeted(
    trimmed,
    new ScanBudget(Math.max(trimmed.length * 4, 64)),
  );
  return decoded ?? trimmed;
}

function fallbackTokenShouldDrop(token: string): boolean {
  const trimmed = token.trim();
  if (!trimmed) return false;
  let eqIdx = -1;
  for (const marker of ['=', '＝', '%3D', '%3d']) {
    const pos = trimmed.indexOf(marker);
    if (pos >= 0 && (eqIdx < 0 || pos < eqIdx)) eqIdx = pos;
  }
  const rawKey = eqIdx >= 0 ? trimmed.slice(0, eqIdx) : trimmed;
  const hasEq = eqIdx >= 0;
  if (rawKey.length > 512) {
    const nested = rawKey.split('%25').length - 1 >= 8;
    let pct = 0;
    for (let k = 0; k < rawKey.length; k += 1) {
      if (rawKey[k] === '%') pct += 1;
    }
    const percentHeavy = pct > rawKey.length / 2;
    return hasEq && (nested || percentHeavy);
  }
  const key = fallbackDecodeKey(rawKey);
  return (
    isSensitiveXsecParam(key) ||
    shouldDropParamKey(key, 'tracking')
  );
}


function fallbackNormalizeChunk(
  chunk: LayerView,
  maxIters: number,
  budget: ScanBudget,
): { view: LayerView; complete: boolean } {
  let current = chunk;
  for (let round = 0; round < maxIters; round += 1) {
    const before = current.text;
    if (current.text.includes('\\') || hasControlCssEscape(current.text)) {
      const [text, local] = decodeEscapesWithMap(current.text);
      if (text !== current.text) {
        current = { text, map: composeLocalMap(local, current.map) };
      }
    }
    if (!isAsciiString(current.text)) {
      current = viewNfkc(current);
    }
    if (current.text.includes('&')) {
      const entity = viewEntityOnce(current);
      if (entity) current = entity;
    }
    if (current.text.includes('%')) {
      const child = viewPercentChild(current);
      if (child) current = child;
    }
    if (!budget.charge(current.text.length + before.length, 1)) {
      return { view: current, complete: false };
    }
    if (current.text === before) return { view: current, complete: true };
  }
  return { view: current, complete: false };
}

function utf8ByteLength(text: string): number {
  let bytes = 0;
  for (let i = 0; i < text.length; ) {
    const cp = text.codePointAt(i)!;
    bytes += cp <= 0x7f ? 1 : cp <= 0x7ff ? 2 : cp <= 0xffff ? 3 : 4;
    i += cp > 0xffff ? 2 : 1;
  }
  return bytes;
}

function fallbackNormalizeView(
  raw: string,
  budget: ScanBudget,
): { view: LayerView; incompleteSpans: ByteSpan[] } {
  let base = rootView(raw);
  if (base.text.includes('\\') || hasControlCssEscape(base.text)) {
    const [text, local] = decodeEscapesWithMap(base.text);
    if (text !== base.text) {
      base = { text, map: composeLocalMap(local, base.map) };
    }
  }
  let text = '';
  const map: ByteSpan[] = [];
  const incompleteSpans: ByteSpan[] = [];
  let pos = 0;
  while (pos < base.text.length) {
    const ch = String.fromCodePoint(base.text.codePointAt(pos)!);
    if (/\s/.test(ch)) {
      const end = pos + ch.length;
      text += base.text.slice(pos, end);
      for (let k = pos; k < end; k += 1) map.push(base.map[k]!);
      pos = end;
      continue;
    }
    const start = pos;
    while (pos < base.text.length) {
      const c = String.fromCodePoint(base.text.codePointAt(pos)!);
      if (/\s/.test(c)) break;
      pos += c.length;
    }
    const chunk: LayerView = {
      text: base.text.slice(start, pos),
      map: base.map.slice(start, pos),
    };
    const maxIters = utf8ByteLength(chunk.text) > 32768 ? 12 : 128;
    const result = fallbackNormalizeChunk(chunk, maxIters, budget);
    if (!result.complete) {
      const a = chunk.map[0]?.start;
      const b = chunk.map[chunk.map.length - 1]?.end;
      if (a !== undefined && b !== undefined && a < b) {
        incompleteSpans.push({ start: a, end: b });
      }
    }
    text += result.view.text;
    for (const span of result.view.map) map.push(span);
  }
  return { view: { text, map }, incompleteSpans };
}

function fallbackIsTokenDelim(ch: string): boolean {
  return (
    /\s/.test(ch) ||
    '?&;#<>`|"\'()[]{},!、，。．！？：）】》；＆＝'.includes(ch)
  );
}

function fallbackSchemeAt(text: string, i: number): boolean {
  if (i >= text.length) return false;
  if (i > 0 && /[A-Za-z0-9]/.test(text[i - 1]!)) return false;
  const rest = text.slice(i, i + 8).toLowerCase();
  if (rest.startsWith('//')) return true;
  if (rest.startsWith('https://')) return true;
  if (rest.startsWith('http://')) return true;
  return false;
}

function fallbackRawSpanIsAscii(raw: string, map: ByteSpan[], idx: number): boolean {
  const span = map[idx];
  if (!span) return false;
  const value = raw.slice(span.start, span.end);
  return /^[\x00-\x7f]*$/.test(value);
}

function fallbackRawSpanHasSentenceDot(raw: string, map: ByteSpan[], idx: number): boolean {
  const span = map[idx];
  if (!span) return false;
  return /[。．｡！!，；？、]/.test(raw.slice(span.start, span.end));
}

type FallbackToken = {
  start: number;
  end: number;
  group: number;
  drop: boolean;
  sep: [number, number] | null;
};

function fallbackDotInAuthority(text: string, contextStart: number, i: number): boolean {
  const start = Math.min(contextStart, i, text.length);
  const slice = text.slice(start, Math.min(i, text.length));
  const scheme = slice.indexOf('://');
  const afterScheme = scheme >= 0 ? scheme + 3 : 0;
  return !slice.slice(afterScheme).includes('/');
}

function fallbackSuffixSensitiveBeforeBoundary(text: string, from: number): boolean {
  const start = Math.min(from, text.length);
  let i = start;
  while (i < text.length) {
    const ch = String.fromCodePoint(text.codePointAt(i)!);
    if (/\s/.test(ch)) {
      if (ch === '\n' || ch === '\r') break;
      let j = i + ch.length;
      while (j < text.length) {
        const c = String.fromCodePoint(text.codePointAt(j)!);
        if (!/\s/.test(c)) break;
        j += c.length;
      }
      if (
        j < text.length &&
        (fallbackSchemeAt(text, j) || detectUrlStart(text, j) !== 'none')
      ) {
        break;
      }
      i += ch.length;
      continue;
    }
    if ('<>`|"\'｜'.includes(ch)) break;
    i += ch.length;
  }
  const segment = text.slice(start, i).toLowerCase();
  return segment.includes('xsec_token') || segment.includes('xsec_source');
}

function percentDecodeCollapsed(input: string): string {
  if (!input.includes('%')) return input;
  const bytes = new TextEncoder().encode(input);
  const out: number[] = [];
  let i = 0;
  while (i < bytes.length) {
    if (bytes[i] === 0x25) {
      let j = i + 1;
      let folded = false;
      while (j + 1 < bytes.length && bytes[j] === 0x32 && bytes[j + 1] === 0x35) {
        j += 2;
        folded = true;
      }
      if (j + 1 < bytes.length) {
        const high = hexNibble(bytes[j]!);
        const low = hexNibble(bytes[j + 1]!);
        if (high !== null && low !== null) {
          out.push((high << 4) | low);
          i = j + 2;
          continue;
        }
      }
      if (folded) {
        out.push(0x25);
        i = j;
        continue;
      }
    }
    out.push(bytes[i]!);
    i += 1;
  }
  return new TextDecoder('utf-8').decode(new Uint8Array(out));
}

function decodeHtmlEntitiesCollapsed(input: string): string {
  if (!input.includes('&')) return input;
  let out = '';
  let i = 0;
  let changed = false;
  while (i < input.length) {
    if (input[i] === '&') {
      let j = i + 1;
      let folded = false;
      while (input.startsWith('amp;', j)) {
        j += 4;
        folded = true;
      }
      if (folded) {
        const synthetic = `&${input.slice(j, Math.min(input.length, j + 64))}`;
        const entity = htmlEntityAt(synthetic, 0);
        if (entity) {
          out += entity[0];
          i = j + (entity[1] - 1);
          changed = true;
          continue;
        }
        out += '&';
        i = j;
        changed = true;
        continue;
      }
      const entity = htmlEntityAt(input, i);
      if (entity) {
        out += entity[0];
        i += entity[1];
        changed = true;
        continue;
      }
    }
    const code = input.codePointAt(i)!;
    const ch = String.fromCodePoint(code);
    out += ch;
    i += ch.length;
  }
  return changed ? out : input;
}

function fallbackDecodedResidualSensitive(value: string): boolean {
  const lower = value.toLowerCase();
  const hasKey = lower.includes('xsec_token') || lower.includes('xsec_source');
  if (!hasKey) return false;
  if (lower.includes('xiaohongshu')) return true;
  if (lower.includes('http://') || lower.includes('https://') || lower.includes('//')) {
    return false;
  }
  return true;
}

function fallbackResidualLooksSensitive(residual: string): boolean {
  let current = residual;
  const budget = new ScanBudget(residual.length);
  const bslash = String.fromCharCode(92);
  let complete = false;
  for (let round = 0; round < 4096; round += 1) {
    const before = current;
    if (current.includes(bslash) || hasControlCssEscape(current)) {
      const [text] = decodeEscapesWithMap(current);
      if (text !== current) current = text;
    }
    if (!isAsciiString(current)) current = mapHostUnicode(current);
    if (current.includes('&')) current = decodeHtmlEntitiesCollapsed(current);
    if (current.includes('%')) current = percentDecodeCollapsed(current);
    if (!budget.charge(current.length + before.length, 1)) break;
    if (current === before) {
      complete = true;
      break;
    }
  }
  if (fallbackDecodedResidualSensitive(current)) return true;
  if (
    !complete &&
    (current.includes('%') ||
      current.includes('&') ||
      current.includes(bslash) ||
      !isAsciiString(current))
  ) {
    return true;
  }
  return false;
}

function rawWindowAfterSpans(
  raw: string,
  start: number,
  end: number,
  spans: ByteSpan[],
): string {
  const slice = raw.slice(start, end);
  const local: ByteSpan[] = [];
  for (const span of spans) {
    const a = Math.max(start, span.start);
    const b = Math.min(end, span.end);
    if (a < b) local.push({ start: a - start, end: b - start });
  }
  return applyRawSpans(slice, local);
}

function scrubSensitiveTokensFallback(raw: string): string {
  const localBudget = new ScanBudget(raw.length);
  const { view: norm, incompleteSpans } = fallbackNormalizeView(raw, localBudget);
  const text = norm.text;
  if (!text) return raw;
  const tokens: FallbackToken[] = [];
  const groups: ([number, number] | null)[] = [null];
  let group = 0;
  let contextStart = 0;
  let queryActive = false;
  let pendingSep: [number, number] | null = null;
  let i = 0;
  while (i < text.length) {
    const ch = String.fromCodePoint(text.codePointAt(i)!);
    const next = i + ch.length;
    if (fallbackSchemeAt(text, i)) {
      contextStart = i;
      queryActive = false;
      pendingSep = null;
    }
    if (
      fallbackRawSpanHasSentenceDot(raw, norm.map, i) &&
      !fallbackDotInAuthority(text, contextStart, i)
    ) {
      let j = next;
      while (j < text.length) {
        const c = String.fromCodePoint(text.codePointAt(j)!);
        if (!/\s/.test(c)) break;
        j += c.length;
      }
      const suffixStartsUrl =
        j < text.length &&
        (fallbackSchemeAt(text, j) || detectUrlStart(text, j) !== 'none');
      const keepContext =
        !suffixStartsUrl && fallbackSuffixSensitiveBeforeBoundary(text, next);
      if (suffixStartsUrl || !keepContext) {
        pendingSep = null;
        contextStart = next;
        queryActive = false;
        groups.push(null);
        group = groups.length - 1;
        i = next;
        continue;
      }
      if (ch === '.') {
        pendingSep = null;
        groups.push(null);
        group = groups.length - 1;
        i = next;
        continue;
      }
    }
    if (/\s/.test(ch)) {
      let j = next;
      while (j < text.length) {
        const c = String.fromCodePoint(text.codePointAt(j)!);
        if (!/\s/.test(c)) break;
        j += c.length;
      }
      const newline = ch === '\n' || ch === '\r';
      const lookaheadUrl =
        j < text.length &&
        (fallbackSchemeAt(text, j) || detectUrlStart(text, j) !== 'none');
      if (newline || !queryActive || lookaheadUrl) {
        contextStart = j;
        queryActive = false;
        pendingSep = null;
      } else {
        pendingSep = null;
      }
      i = j;
      continue;
    }
    if ('<>`|"\'｜'.includes(ch)) {
      contextStart = next;
      queryActive = false;
      pendingSep = null;
      groups.push(null);
      group = groups.length - 1;
      i = next;
      continue;
    }
    if (ch === '?' || ch === '#') {
      groups.push([i, next]);
      group = groups.length - 1;
      queryActive = true;
      pendingSep = null;
      i = next;
      continue;
    }
    if (ch === '&' || ch === ';') {
      pendingSep = fallbackRawSpanIsAscii(raw, norm.map, i) ? [i, next] : null;
      i = next;
      continue;
    }
    if (ch === ':' && tailStartsXsecParam(text.slice(next))) {
      pendingSep = null;
      i = next;
      continue;
    }
    if (fallbackIsTokenDelim(ch)) {
      pendingSep = null;
      if (ch !== ':' && ch !== '=') {
        groups.push(null);
        group = groups.length - 1;
      }
      i = next;
      continue;
    }
    let j = next;
    while (j < text.length) {
      const c = String.fromCodePoint(text.codePointAt(j)!);
      if (
        fallbackIsTokenDelim(c) ||
        (c === '.' &&
          fallbackRawSpanHasSentenceDot(raw, norm.map, j) &&
          !fallbackDotInAuthority(text, contextStart, j)) ||
        (c === ':' && tailStartsXsecParam(text.slice(j + c.length))) ||
        (j > i && /^[xX]$/.test(c) && tailStartsXsecParam(text.slice(j)))
      )
        break;
      j += c.length;
    }
    const tokenText = text.slice(i, j);
    const ctx = text.slice(Math.min(contextStart, i), i);
    const looksXhs = fallbackRegionLooksXhs(ctx);
    const drop = looksXhs && fallbackTokenShouldDrop(tokenText);
    tokens.push({
      start: i,
      end: j,
      group,
      drop,
      sep: pendingSep,
    });
    pendingSep = null;
    i = j;
  }
  const normSpans: [number, number][] = [];
  for (let g = 0; g < groups.length; g += 1) {
    const startSep = groups[g] ?? null;
    const idxs: number[] = [];
    for (let idx = 0; idx < tokens.length; idx += 1) {
      if (tokens[idx]!.group === g) idxs.push(idx);
    }
    if (!idxs.length) continue;
    const anyKept = idxs.some((idx) => !tokens[idx]!.drop);
    if (!anyKept) {
      const start = startSep ? startSep[0] : tokens[idxs[0]!]!.start;
      const end = tokens[idxs[idxs.length - 1]!]!.end;
      if (start < end) normSpans.push([start, end]);
      continue;
    }
    let pos = 0;
    while (pos < idxs.length) {
      if (!tokens[idxs[pos]!]!.drop) {
        pos += 1;
        continue;
      }
      const runStart = pos;
      while (pos < idxs.length && tokens[idxs[pos]!]!.drop) pos += 1;
      const runEnd = pos;
      const first = tokens[idxs[runStart]!]!;
      const last = tokens[idxs[runEnd - 1]!]!;
      if (runStart === 0) {
        const start = first.start;
        let end = last.end;
        if (runEnd < idxs.length) {
          const nextTok = tokens[idxs[runEnd]!]!;
          if (nextTok.sep) end = nextTok.start;
        }
        if (start < end) normSpans.push([start, end]);
      } else {
        const start = first.sep ? first.sep[0] : first.start;
        if (start < last.end) normSpans.push([start, last.end]);
      }
    }
  }
  const rawSpans: ByteSpan[] = [];
  for (const [start, end] of normSpans) {
    if (start >= end || end > norm.map.length) continue;
    const a = norm.map[start]!.start;
    const b = norm.map[end - 1]!.end;
    if (a < b) rawSpans.push({ start: a, end: b });
  }
  for (const span of incompleteSpans) {
    const residual = rawWindowAfterSpans(raw, span.start, span.end, rawSpans);
    if (fallbackResidualLooksSensitive(residual)) rawSpans.push(span);
  }
  return applyRawSpans(raw, rawSpans);
}

export function scrubXhsUrlText(raw: string): string {
  const budget = new ScanBudget(raw.length);
  let cleaned = raw;
  if (cleaned.includes('\\') || hasControlCssEscape(cleaned)) {
    cleaned = scrubEscapedUrls(cleaned, 0, budget);
  }
  cleaned = scrubXhsUrlTextDepth(cleaned, 0, budget);
  cleaned = scrubEncodedCandidatesTop(cleaned, 0, budget);
  cleaned = scrubBareXhsHostsTop(cleaned, 0, budget);
  if (cleaned.includes('\\') || hasControlCssEscape(cleaned)) {
    cleaned = scrubEscapedUrls(cleaned, 0, budget);
  }
  if (budget.isExhausted()) return scrubSensitiveTokensFallback(raw);
  return cleaned;
}

/** 就地清理子树里可能带 token 的链接、媒体地址、所有属性、内联 style 与 `<style>` 文本。 */
export function scrubXhsUrlAttributes(root: ParentNode): void {
  const elements: Element[] = [];
  if (root instanceof Element) elements.push(root);
  elements.push(...Array.from(root.querySelectorAll('*')));
  for (const el of elements) {
    if (el.tagName.toLowerCase() === 'style') {
      const css = el.textContent ?? '';
      const cleaned = scrubXhsUrlText(css);
      if (cleaned !== css) el.textContent = cleaned;
    }
    for (const attr of Array.from(el.attributes)) {
      const raw = attr.value;
      if (!raw) continue;
      const cleaned = scrubXhsUrlText(raw);
      if (cleaned !== raw) el.setAttribute(attr.name, cleaned);
    }
  }
  const doc = (root instanceof Document ? root : root.ownerDocument) ?? document;
  const walker = doc.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  while (walker.nextNode()) {
    const node = walker.currentNode;
    const raw = node.nodeValue ?? '';
    const cleaned = scrubXhsUrlText(raw);
    if (cleaned !== raw) node.nodeValue = cleaned;
  }
}

/**
 * 小红书本机私有打开地址：仅保留笔记路径与打开来源所需的 `xsec_token`，
 * 剥离 `xsec_source`、utm/share 等其余参数（真实浏览器实测仅 token 即可打开）。
 * 返回值只允许进入 item.json 私有字段或打开动作，绝不用于展示/导出/快照/日志。
 */
export function xhsPrivateOpenUrl(raw: string): string {
  const value = (raw ?? '').trim();
  if (!value) return '';
  try {
    const url = new URL(value.replace(/&amp;/g, '&'));
    if (!XHS_HOST_RE.test(url.hostname)) return '';
    if (!XHS_NOTE_PATH_RE.test(url.pathname)) return '';
    const token = url.searchParams.get('xsec_token')?.trim() ?? '';
    if (!token) return '';
    const out = new URL(`${url.origin}${url.pathname}`);
    out.searchParams.set('xsec_token', token);
    return out.href;
  } catch {
    return '';
  }
}
