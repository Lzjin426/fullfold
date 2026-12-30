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

function isSensitiveXsecParam(key: string): boolean {
  const lower = key.trim().toLowerCase();
  return lower === 'xsec_token' || lower === 'xsec_source';
}

function shouldDropParamKey(key: string, mode: ParamDropMode): boolean {
  if (mode === 'none') return false;
  if (mode === 'sensitive') return isSensitiveXsecParam(key);
  return isTrackingParam(key);
}

function decodeKeyForMatch(raw: string): string {
  let key = decodeHtmlEntitiesLite(raw.trim());
  for (let i = 0; i < 12; i += 1) {
    const next = percentDecodeOnce(key);
    if (next === key) break;
    key = next;
  }
  return key.trim();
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
const CHINESE_URL_DELIMITERS = '，。；、！？：）】》';

function decodeHtmlEntitiesLite(input: string): string {
  const codePoint = (value: number, fallback: string): string => {
    if (!Number.isFinite(value) || value < 0 || value > 0x10ffff) return fallback;
    try {
      return String.fromCodePoint(value);
    } catch {
      return fallback;
    }
  };
  return input
    .replace(/&#x([0-9a-f]+);?/gi, (m, hex: string) => codePoint(parseInt(hex, 16), m))
    .replace(/&#([0-9]+);?/g, (m, dec: string) => codePoint(parseInt(dec, 10), m))
    .replace(/&(colon|quest|amp|quot|apos|lt|gt|nbsp|sol);/gi, (m, name: string) => {
      const map: Record<string, string> = {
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
      return map[name.toLowerCase()] ?? m;
    });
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

function findRawDelimiterOutsideEntities(raw: string, delims: Set<string>): number | null {
  let index = 0;
  while (index < raw.length) {
    const entity = raw[index] === '&' ? htmlEntityAt(raw, index) : null;
    if (entity) {
      index += entity[1];
      continue;
    }
    const code = raw.codePointAt(index)!;
    const ch = String.fromCodePoint(code);
    if (delims.has(ch)) return index;
    index += ch.length;
  }
  return null;
}

function pushMappedChar(
  out: { text: string; map: ByteSpan[] },
  ch: string,
  start: number,
  end: number,
): void {
  out.text += ch;
  for (let k = 0; k < ch.length; k += 1) out.map.push({ start, end });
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

type DecodeStep = 'entities' | 'percent';

function decodeLayers(raw: string, maxSteps: number): [string[], DecodeStep[]] {
  const layers: string[] = [raw];
  const steps: DecodeStep[] = [];
  let current = raw;
  for (let step = 0; step < maxSteps; step += 1) {
    let nextStep: DecodeStep | null = null;
    let next = current;
    if (current.includes('&')) {
      const decoded = decodeHtmlEntitiesLite(current);
      if (decoded !== current) {
        next = decoded;
        nextStep = 'entities';
      }
    }
    if (nextStep === null && current.includes('%')) {
      const decoded = percentDecodeOnce(current);
      if (decoded !== current) {
        next = decoded;
        nextStep = 'percent';
      }
    }
    if (nextStep === null) break;
    steps.push(nextStep);
    layers.push(next);
    current = next;
  }
  return [layers, steps];
}

function buildStepMap(step: DecodeStep, input: string): ByteSpan[] {
  if (step === 'entities') {
    const decoded = decodeEntitiesOnceWithMap(input);
    if (decoded) return decoded[1];
  } else {
    const decoded = decodePercentOnceWithMap(input);
    if (decoded) return decoded[1];
  }
  return Array.from({ length: input.length }, (_, index) => ({ start: index, end: index + 1 }));
}

function isAsciiString(input: string): boolean {
  for (let i = 0; i < input.length; i += 1) {
    if (input.charCodeAt(i) >= 0x80) return false;
  }
  return true;
}

function isFullyPercentEncoded(input: string): boolean {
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

function mapLayerSpansToRaw(
  layers: string[],
  steps: DecodeStep[],
  spansByLayer: ByteSpan[][],
): ByteSpan[] {
  const n = layers.length;
  if (n === 0 || spansByLayer.length === 0) return [];
  while (spansByLayer.length < n) spansByLayer.push([]);
  let active = spansByLayer[n - 1]!.slice();
  for (let stepIndex = n - 2; stepIndex >= 0; stepIndex -= 1) {
    const input = layers[stepIndex]!;
    const output = layers[stepIndex + 1]!;
    const mapped: ByteSpan[] = [];
    if (
      steps[stepIndex] === 'percent' &&
      isAsciiString(output) &&
      isFullyPercentEncoded(input)
    ) {
      for (const span of active) {
        if (span.start < span.end) {
          mapped.push({ start: span.start * 3, end: span.end * 3 });
        }
      }
    } else {
      const map = buildStepMap(steps[stepIndex]!, input);
      for (const span of active) {
        if (span.start < span.end && span.end <= map.length) {
          const start = map[span.start]!.start;
          const end = map[span.end - 1]!.end;
          if (start < end) mapped.push({ start, end });
        }
      }
    }
    const layerSpans = spansByLayer[stepIndex];
    if (layerSpans) mapped.push(...layerSpans);
    active = mapped;
  }
  return active;
}

function mapFinalSpansToRaw(
  layers: string[],
  steps: DecodeStep[],
  spans: ByteSpan[],
): ByteSpan[] {
  if (!spans.length || !layers.length) return [];
  const perLayer: ByteSpan[][] = layers.map(() => []);
  perLayer[layers.length - 1] = spans.map((span) => ({ ...span }));
  return mapLayerSpansToRaw(layers, steps, perLayer);
}

function normalizeHostWithMap(input: string): [string, ByteSpan[]] {
  const out: { text: string; map: ByteSpan[] } = { text: '', map: [] };
  for (let i = 0; i < input.length; ) {
    const code = input.codePointAt(i)!;
    const ch = String.fromCodePoint(code);
    const mapped = mapHostUnicode(ch);
    for (const mch of mapped) pushMappedChar(out, mch, i, i + ch.length);
    i += ch.length;
  }
  return [out.text, out.map];
}

function hasNonAscii(input: string): boolean {
  for (const ch of input) {
    if (ch.codePointAt(0)! >= 0x80) return true;
  }
  return false;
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

function mapHostUnicode(input: string): string {
  let out = '';
  for (const ch of input) {
    const code = ch.codePointAt(0)!;
    if (ch === '\u3002' || ch === '\uFF0E' || ch === '\uFF61') {
      out += '.';
    } else if (code >= 0xff01 && code <= 0xff5e) {
      out += String.fromCodePoint(code - 0xfee0);
    } else if (code === 0x3000) {
      out += ' ';
    } else {
      out += ch;
    }
  }
  return out;
}

function textLayerMentionsXhsUrl(text: string): boolean {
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
      if (classifyHost(extractHostRaw(authority)) === 'xhs') return true;
    }
  }
  return false;
}

function textMentionsXhsUrl(text: string): boolean {
  if (!text) return false;
  let current = decodeHtmlEntitiesLite(text);
  for (let i = 0; i <= 12; i += 1) {
    if (textLayerMentionsXhsUrl(current)) return true;
    const next = percentDecodeOnce(current);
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

function classifyHost(rawHost: string): HostClass {
  let decoded = decodeHtmlEntitiesLite(rawHost);
  for (let i = 0; i < 8; i += 1) {
    const next = percentDecodeOnce(decoded);
    if (next === decoded) break;
    decoded = next;
  }
  const mapped = mapHostUnicode(decoded);
  const trimmed = mapped.trim().replace(/^\.+|\.+$/g, '').toLowerCase();
  if (!trimmed || /[\s\x00-\x1f]/.test(trimmed)) return 'uncertain';
  try {
    const parsed = new URL(`http://${trimmed}/`);
    const normalized = parsed.hostname.replace(/\.+$/g, '').toLowerCase();
    if (normalized === 'xiaohongshu.com' || normalized.endsWith('.xiaohongshu.com')) {
      return 'xhs';
    }
    if (
      !/^[a-z0-9._\-[\]:]+$/.test(normalized) ||
      normalized.includes('..') ||
      normalized.startsWith('.')
    ) {
      return 'uncertain';
    }
    return 'other';
  } catch {
    if (trimmed === 'xiaohongshu.com' || trimmed.endsWith('.xiaohongshu.com')) {
      return 'xhs';
    }
    return 'uncertain';
  }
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
function scanUrlEnd(raw: string, start: number, quote: QuoteTerminator | null): [number, number] {
  const boundedStart = Math.min(start, raw.length);
  const schemeSep = raw.indexOf('://', boundedStart);
  const authorityStart =
    schemeSep >= 0 ? schemeSep + 3 : raw.startsWith('//', boundedStart) ? boundedStart + 2 : boundedStart;
  const authorityTail = raw.slice(Math.min(authorityStart, raw.length));
  const authorityMatch = authorityTail.match(/[/?#\\]/);
  const authorityEnd = authorityMatch
    ? authorityStart + (authorityMatch.index ?? 0)
    : raw.length;
  let i = Math.min(start, raw.length);
  let paren = 0;
  let bracket = 0;
  let brace = 0;
  while (i < raw.length) {
    const ch = raw[i]!;
    if (/\s/.test(ch) || ['<', '>', '`', '|'].includes(ch)) break;
    if (quote) {
      if (quote.kind === 'literal' && ch === quote.ch) break;
      if (quote.kind === 'entity' && ch === '&' && startsQuoteEntity(raw.slice(i))) break;
    }
    const inAuthority = i >= authorityStart && i < authorityEnd;
    if (CHINESE_URL_DELIMITERS.includes(ch) && (ch !== '。' || !inAuthority)) break;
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

function scrubNestedValue(
  raw: string,
  depth: number,
  mode: ParamDropMode,
): [string, boolean] {
  if (!raw || depth > 30) return [raw, false];
  const direct = scrubXhsUrlTextDepth(raw, depth + 1);
  if (direct !== raw) return [direct, true];
  const layered = scrubLayeredPercentUrls(raw, depth + 1);
  if (layered !== raw) return [layered, true];
  if (mode === 'none') return [raw, false];
  return scrubQueryParts(raw, mode, depth + 1);
}

type ByteSpan = { start: number; end: number };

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

function cleanKeptQueryToken(
  raw: string,
  rawStart: number,
  rawEnd: number,
  eqRaw: ByteSpan | null,
  mode: ParamDropMode,
  depth: number,
): [string, boolean] {
  const tokenRaw = raw.slice(rawStart, rawEnd);
  const direct = scrubXhsUrlTextDepth(tokenRaw, depth + 1);
  if (direct !== tokenRaw) return [direct, true];
  if (!eqRaw) return [tokenRaw, false];
  if (
    eqRaw.start < rawStart ||
    eqRaw.end > rawEnd ||
    eqRaw.start >= eqRaw.end
  ) {
    return [tokenRaw, false];
  }
  const value = raw.slice(eqRaw.end, rawEnd);
  const [cleanedValue, valueChanged] = scrubNestedValue(value, depth + 1, mode);
  if (!valueChanged) return [tokenRaw, false];
  return [
    raw.slice(rawStart, eqRaw.start) +
      raw.slice(eqRaw.start, eqRaw.end) +
      cleanedValue,
    true,
  ];
}

function scrubQueryTokenSegments(
  raw: string,
  mode: ParamDropMode,
  depth: number,
): [string, boolean] {
  if (!raw || depth > 30) return [raw, false];
  const [layers, steps] = decodeLayers(raw, 24);
  const view = layers[layers.length - 1] ?? '';
  if (!view) return [raw, false];
  const viewTokens: Array<[number, number]> = [];
  let tokenStart = 0;
  let i = 0;
  while (i < view.length) {
    if (view[i] === '&' || view[i] === ';') {
      if (tokenStart < i) viewTokens.push([tokenStart, i]);
      i += 1;
      tokenStart = i;
    } else {
      i += 1;
    }
  }
  if (tokenStart < view.length) viewTokens.push([tokenStart, view.length]);
  if (!viewTokens.length) return [raw, false];
  type TokenMeta = {
    vs: number;
    ve: number;
    eqV: [number, number] | null;
    tokenBatch: number;
    eqBatch: number | null;
  };
  const batch: ByteSpan[] = [];
  const metas: TokenMeta[] = [];
  for (const [vs, ve] of viewTokens) {
    const rel = view.slice(vs, ve).indexOf('=');
    const eqV: [number, number] | null = rel >= 0 ? [vs + rel, vs + rel + 1] : null;
    const tokenBatch = batch.length;
    batch.push({ start: vs, end: ve });
    const eqBatch = eqV
      ? (() => {
          const index = batch.length;
          batch.push({ start: eqV[0], end: eqV[1] });
          return index;
        })()
      : null;
    metas.push({ vs, ve, eqV, tokenBatch, eqBatch });
  }
  const mapped = mapFinalSpansToRaw(layers, steps, batch);
  if (mapped.length !== batch.length) return [raw, false];
  let out = '';
  let changed = false;
  let prevRawEnd = 0;
  for (const meta of metas) {
    const tokenSpan = mapped[meta.tokenBatch]!;
    const rawStart = tokenSpan.start;
    const rawEnd = tokenSpan.end;
    if (rawStart >= rawEnd || rawEnd > raw.length || rawStart < prevRawEnd) continue;
    const eqRaw = meta.eqBatch !== null ? mapped[meta.eqBatch]! : null;
    const keyView = meta.eqV
      ? view.slice(meta.vs, meta.eqV[0])
      : view.slice(meta.vs, meta.ve);
    if (mode !== 'none') {
      const key = decodeKeyForMatch(keyView);
      if (shouldDropParamKey(key, mode)) {
        changed = true;
        prevRawEnd = rawEnd;
        continue;
      }
    }
    const sepRaw = raw.slice(prevRawEnd, rawStart);
    const eqValid =
      eqRaw && eqRaw.start >= rawStart && eqRaw.end <= rawEnd && eqRaw.start < eqRaw.end
        ? eqRaw
        : null;
    const [cleanedToken, tokenChanged] = cleanKeptQueryToken(
      raw,
      rawStart,
      rawEnd,
      eqValid,
      mode,
      depth,
    );
    if (out) out += sepRaw || '&';
    out += cleanedToken;
    changed = changed || tokenChanged;
    prevRawEnd = rawEnd;
  }
  if (!changed) return [raw, false];
  return [out, true];
}

/// 顶层 query 参数先按原始字面/HTML 实体分隔符切成 token，再对每个 token 做嵌套
/// URL 清洗与（适用模式下）解码层分隔符/编码等号参数处理，保留未命中原始字节。
function scrubQueryParts(
  raw: string,
  mode: ParamDropMode,
  depth: number,
): [string, boolean] {
  if (!raw || depth > 30) return [raw, false];
  const rawTokens: Array<[number, number]> = [];
  let tokenStart = 0;
  let i = 0;
  while (i < raw.length) {
    if (raw[i] === '&') {
      const entity = htmlEntityAt(raw, i);
      if (entity) {
        if (entity[0] === '&' || entity[0] === ';') {
          if (tokenStart < i) rawTokens.push([tokenStart, i]);
          i += entity[1];
          tokenStart = i;
          continue;
        }
        i += entity[1];
        continue;
      }
    }
    if (raw[i] === '&' || raw[i] === ';') {
      if (tokenStart < i) rawTokens.push([tokenStart, i]);
      i += 1;
      tokenStart = i;
      continue;
    }
    const ch = String.fromCodePoint(raw.codePointAt(i)!);
    i += ch.length;
  }
  if (tokenStart < raw.length) rawTokens.push([tokenStart, raw.length]);
  if (!rawTokens.length) return [raw, false];
  let out = '';
  let changed = false;
  let prevRawEnd = 0;
  for (const [start, end] of rawTokens) {
    const tokenRaw = raw.slice(start, end);
    let cleaned = tokenRaw;
    let localChanged = false;
    const direct = scrubXhsUrlTextDepth(cleaned, depth + 1);
    if (direct !== cleaned) {
      cleaned = direct;
      localChanged = true;
    }
    const layered = scrubLayeredPercentUrls(cleaned, depth + 1);
    if (layered !== cleaned) {
      cleaned = layered;
      localChanged = true;
    }
    if (mode !== 'none') {
      const [segmentCleaned, segmentChanged] = scrubQueryTokenSegments(cleaned, mode, depth + 1);
      if (segmentChanged) {
        cleaned = segmentCleaned;
        localChanged = true;
      }
    }
    const sepRaw = raw.slice(prevRawEnd, start);
    changed = changed || localChanged;
    if (!cleaned && localChanged) {
      prevRawEnd = end;
      continue;
    }
    if (out) out += sepRaw || '&';
    out += cleaned;
    prevRawEnd = end;
  }
  if (!changed) return [raw, false];
  return [out, true];
}

function collectQueryParamDeletions(
  decoded: string,
  contentStart: number,
  contentEnd: number,
  delimiterPos: number | null,
  mode: ParamDropMode,
  out: ByteSpan[],
): void {
  if (contentStart >= contentEnd || mode === 'none') return;
  const tokens: Array<{ start: number; end: number; sep: number | null }> = [];
  let partStart = contentStart;
  let sepStart: number | null = null;
  let i = contentStart;
  while (i < contentEnd) {
    const entity = decoded[i] === '&' ? htmlEntityAt(decoded, i) : null;
    if (entity && i + entity[1] <= contentEnd) {
      if (entity[0] === '&' || entity[0] === ';') {
        tokens.push({ start: partStart, end: i, sep: sepStart });
        sepStart = i;
        i += entity[1];
        partStart = i;
        continue;
      }
      i += entity[1];
      continue;
    }
    const ch = decoded[i]!;
    if (ch === '&' || ch === ';') {
      tokens.push({ start: partStart, end: i, sep: sepStart });
      sepStart = i;
      partStart = i + 1;
    }
    i += 1;
  }
  tokens.push({ start: partStart, end: contentEnd, sep: sepStart });
  const dropped = tokens.map((token) => {
    if (token.start >= token.end) return true;
    const part = decoded.slice(token.start, token.end);
    const eq = part.indexOf('=');
    const key = eq >= 0 ? part.slice(0, eq) : part;
    return shouldDropParamKey(decodeKeyForMatch(key), mode);
  });
  if (!dropped.some(Boolean)) return;
  if (dropped.every(Boolean)) {
    const start = delimiterPos ?? tokens[0]!.start;
    if (start < contentEnd) out.push({ start, end: contentEnd });
    return;
  }
  let index = 0;
  while (index < tokens.length) {
    if (!dropped[index]) {
      index += 1;
      continue;
    }
    const runStart = index;
    while (index + 1 < tokens.length && dropped[index + 1]) index += 1;
    const runEnd = index;
    const first = tokens[runStart]!;
    const last = tokens[runEnd]!;
    const next = tokens[runEnd + 1];
    if (runStart === 0) {
      if (next) {
        if (first.start < next.start) out.push({ start: first.start, end: next.start });
      } else {
        const start = delimiterPos ?? first.start;
        if (start < last.end) out.push({ start, end: last.end });
      }
    } else {
      const start = first.sep ?? first.start;
      if (start < last.end) out.push({ start, end: last.end });
    }
    index += 1;
  }
}

function collectDecodedCandidateRedactions(
  decoded: string,
  start: number,
  end: number,
  depth: number,
  out: ByteSpan[],
  allowBare = false,
): void {
  if (depth > 30 || start >= end) return;
  const candidate = decoded.slice(start, end);
  const lower = candidate.toLowerCase();
  const singleSlash = candidate.startsWith('/') && !candidate.startsWith('//');
  let restRel = -1;
  let bare = false;
  if (candidate.startsWith('//')) {
    restRel = 2;
  } else if (lower.startsWith('http://')) {
    restRel = 7;
  } else if (lower.startsWith('https://')) {
    restRel = 8;
  } else if (lower.startsWith('https:/')) {
    restRel = 7;
  } else if (lower.startsWith('http:/')) {
    restRel = 6;
  } else if (singleSlash) {
    restRel = 1;
  } else {
    const pos = candidate.indexOf('://');
    if (pos >= 0) {
      const scheme = candidate.slice(0, pos);
      if (!/^[a-zA-Z][a-zA-Z0-9+.-]*$/.test(scheme)) return;
      restRel = pos + 3;
    } else if (allowBare) {
      restRel = 0;
      bare = true;
    } else {
      return;
    }
  }
  const restStart = start + restRel;
  if (restStart >= end) return;
  const authorityRel = findRawDelimiterOutsideEntities(
    decoded.slice(restStart, end),
    new Set(['/', '?', '#', '\\']),
  );
  const authorityEnd = authorityRel !== null ? restStart + authorityRel : end;
  const authority = decoded.slice(restStart, authorityEnd);
  const hostClass = classifyHost(extractHostRaw(authority));
  if ((bare || singleSlash) && hostClass !== 'xhs') return;
  let beforeFragmentEnd = end;
  let fragment: [number, number] | null = null;
  const hashRel = findRawDelimiterOutsideEntities(
    decoded.slice(authorityEnd, end),
    new Set(['#']),
  );
  if (hashRel !== null) {
    const hash = authorityEnd + hashRel;
    beforeFragmentEnd = hash;
    fragment = [hash + 1, end];
  }
  let pathEnd = beforeFragmentEnd;
  let query: [number, number] | null = null;
  const queryRel = findRawDelimiterOutsideEntities(
    decoded.slice(authorityEnd, beforeFragmentEnd),
    new Set(['?']),
  );
  if (queryRel !== null) {
    const question = authorityEnd + queryRel;
    pathEnd = question;
    query = [question + 1, beforeFragmentEnd];
  }
  const path = decoded.slice(authorityEnd, pathEnd);
  const pathMentions = !!path && textMentionsXhsUrl(path);
  const mode: ParamDropMode =
    hostClass === 'xhs'
      ? 'tracking'
      : hostClass === 'uncertain'
        ? 'sensitive'
        : pathMentions
          ? 'sensitive'
          : 'none';
  if (mode === 'none') return;
  if (pathEnd > authorityEnd) {
    collectQueryParamDeletions(decoded, authorityEnd, pathEnd, null, mode, out);
  }
  if (query && query[0] < query[1]) {
    collectQueryParamDeletions(decoded, query[0], query[1], query[0] - 1, mode, out);
  }
  if (fragment && fragment[0] < fragment[1]) {
    collectQueryParamDeletions(decoded, fragment[0], fragment[1], fragment[0] - 1, mode, out);
  }
}

type EscapeOrigin = { raw: string; map: ByteSpan[] };

function collectDecodedLayerRedactions(
  decoded: string,
  depth: number,
  out: ByteSpan[],
  origin?: EscapeOrigin,
): void {
  if (!decoded || depth > 30) return;
  const lower = decoded.toLowerCase();
  const allowedFor = (start: number, candidateEnd: number): boolean => {
    if (!origin) return true;
    if (start >= candidateEnd || candidateEnd > origin.map.length) return true;
    const rawStart = origin.map[start]!.start;
    const rawEnd = origin.map[candidateEnd - 1]!.end;
    return rawEnd > rawStart && origin.raw.slice(rawStart, rawEnd).includes('\\');
  };
  for (let i = 0; i + 1 < decoded.length; i += 1) {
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
    if (start < 0) continue;
    const [suffixStart] = scanUrlEnd(decoded, start, quoteTerminatorBefore(decoded, start));
    const candidateEnd = Math.min(Math.max(suffixStart, start + 1), decoded.length);
    if (allowedFor(start, candidateEnd)) {
      collectDecodedCandidateRedactions(decoded, start, candidateEnd, depth + 1, out);
    }
  }
  const needle = 'xiaohongshu.com';
  let search = 0;
  while (search + needle.length <= lower.length) {
    const rel = lower.indexOf(needle, search);
    if (rel < 0) break;
    let hostStart = rel;
    while (hostStart > 0 && /[a-z0-9._%-]/i.test(decoded[hostStart - 1]!)) hostStart -= 1;
    if (hostStart > 0 && /[a-z0-9/:._%-]/i.test(decoded[hostStart - 1]!)) {
      search = rel + needle.length;
      continue;
    }
    const [suffixStart] = scanUrlEnd(
      decoded,
      hostStart,
      quoteTerminatorBefore(decoded, hostStart),
    );
    const candidateEnd = Math.min(Math.max(suffixStart, hostStart + 1), decoded.length);
    if (allowedFor(hostStart, candidateEnd)) {
      collectDecodedCandidateRedactions(decoded, hostStart, candidateEnd, depth + 1, out, true);
    }
    search = rel + needle.length;
  }
  if (hasNonAscii(decoded)) {
    const [normalized, normMap] = normalizeHostWithMap(decoded);
    const lowerNorm = normalized.toLowerCase();
    let searchNorm = 0;
    while (searchNorm + needle.length <= lowerNorm.length) {
      const relNorm = lowerNorm.indexOf(needle, searchNorm);
      if (relNorm < 0) break;
      let hostStart = relNorm;
      while (hostStart > 0 && /[a-z0-9._%-]/i.test(normalized[hostStart - 1]!)) hostStart -= 1;
      if (hostStart > 0 && /[a-z0-9/:._%-]/i.test(normalized[hostStart - 1]!)) {
        searchNorm = relNorm + needle.length;
        continue;
      }
      const decodedStart = normMap[hostStart]?.start ?? decoded.length;
      if (decodedStart >= decoded.length) {
        searchNorm = relNorm + needle.length;
        continue;
      }
      const [suffixStart] = scanUrlEnd(
        decoded,
        decodedStart,
        quoteTerminatorBefore(decoded, decodedStart),
      );
      const candidateEnd = Math.min(Math.max(suffixStart, decodedStart + 1), decoded.length);
      if (allowedFor(decodedStart, candidateEnd)) {
        collectDecodedCandidateRedactions(decoded, decodedStart, candidateEnd, depth + 1, out, true);
      }
      searchNorm = relNorm + needle.length;
    }
  }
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

function scrubEscapedUrls(raw: string, depth: number): string {
  if (!raw.includes('\\') || depth > 30) return raw;
  const [decoded, map] = decodeEscapesWithMap(raw);
  if (decoded === raw) return raw;
  const spans: ByteSpan[] = [];
  collectDecodedLayerRedactions(decoded, depth + 1, spans, { raw, map });
  const rawSpans: ByteSpan[] = [];
  for (const span of spans) {
    if (span.start < span.end && span.end <= map.length) {
      rawSpans.push({ start: map[span.start]!.start, end: map[span.end - 1]!.end });
    }
  }
  return applyRawSpans(raw, rawSpans);
}

function scrubLayeredPercentUrls(raw: string, depth: number): string {
  return scrubLayeredPercentUrlsWith(raw, depth, null);
}

function scrubLayeredPercentUrlsWith(
  raw: string,
  depth: number,
  pathMode: ParamDropMode | null,
): string {
  if (depth > 30 || !raw) return raw;
  const hasInnerParams =
    pathMode !== null &&
    pathMode !== 'none' &&
    (raw.includes(';') || raw.includes('&'));
  if (
    !raw.includes('%') &&
    !raw.includes('&') &&
    !raw.includes(';') &&
    !hasInnerParams
  ) {
    return raw;
  }
  const [layers, steps] = decodeLayers(raw, 24);
  if (layers.length <= 1) {
    const rawSpans: ByteSpan[] = [];
    if (pathMode !== null && pathMode !== 'none' && (raw.includes(';') || raw.includes('&'))) {
      collectQueryParamDeletions(raw, 0, raw.length, null, pathMode, rawSpans);
    }
    return rawSpans.length ? applyRawSpans(raw, rawSpans) : raw;
  }
  const spansByLayer: ByteSpan[][] = [];
  for (const layer of layers) {
    const spans: ByteSpan[] = [];
    collectDecodedLayerRedactions(layer, depth + 1, spans);
    if (pathMode !== null && pathMode !== 'none' && (layer.includes(';') || layer.includes('&'))) {
      collectQueryParamDeletions(layer, 0, layer.length, null, pathMode, spans);
    }
    spansByLayer.push(spans);
  }
  const rawSpans = mapLayerSpansToRaw(layers, steps, spansByLayer);
  return rawSpans.length ? applyRawSpans(raw, rawSpans) : raw;
}

function isEncodedCandidateBoundary(raw: string, pos: number): boolean {
  if (pos === 0) return true;
  const prev = raw[pos - 1]!;
  return !/[a-zA-Z0-9%.]/.test(prev);
}

function prefixCleanableCandidate(text: string): boolean {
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
  return classifyHost(extractHostRaw(rest.slice(0, end))) === 'xhs';
}

function decodedPrefixCleanable(raw: string, start: number): boolean {
  let current = decodeHtmlEntitiesLite(raw.slice(start, start + 512));
  for (let i = 0; i < 12; i += 1) {
    if (prefixCleanableCandidate(current)) return true;
    const next = percentDecodeOnce(current);
    if (next === current) break;
    current = next;
  }
  return false;
}

function scrubEncodedCandidatesTop(raw: string, depth: number): string {
  if (raw.length < 5 || !raw.includes('%') || depth > 30) return raw;
  let out = '';
  let changed = false;
  let cursor = 0;
  let i = 0;
  let failedPrefixStart: number | null = null;
  while (i + 2 < raw.length) {
    if (
      raw[i] !== '%' ||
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
      if (failedPrefixStart === j || !decodedPrefixCleanable(raw, j)) {
        failedPrefixStart = j;
        i += 1;
        continue;
      }
      start = j;
    }
    const [suffixStart, rawEnd] = scanUrlEnd(raw, start, quoteTerminatorBefore(raw, start));
    if (suffixStart <= start) {
      i += 1;
      continue;
    }
    let candidateEnd = suffixStart;
    if (start > 0 && raw[start - 1] === '=') {
      const ampIndex = raw.slice(start, suffixStart).search(/[&;]/);
      if (ampIndex >= 0 && !raw.slice(start, start + ampIndex).includes('?')) {
        candidateEnd = start + ampIndex;
      }
    }
    const candidate = raw.slice(start, candidateEnd);
    const suffix = raw.slice(candidateEnd, rawEnd);
    const value = scrubLayeredPercentUrls(candidate, depth + 1);
    if (value !== candidate) {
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

function scrubBareXhsHostsTop(raw: string, depth: number): string {
  if (raw.length < 25 || depth > 30) return raw;
  const needle = 'xiaohongshu.com';
  const normalized = hasNonAscii(raw) ? normalizeHostWithMap(raw) : null;
  const scan = normalized ? normalized[0] : raw;
  const normMap = normalized ? normalized[1] : null;
  const lower = scan.toLowerCase();
  const resumeIndex = (rawPos: number): number => {
    if (!normMap) return rawPos;
    const index = normMap.findIndex((span) => span.start >= rawPos);
    return index < 0 ? normMap.length : index;
  };
  let out = '';
  let changed = false;
  let cursor = 0;
  let i = 0;
  while (i + needle.length <= lower.length) {
    if (lower[i] !== 'x' || lower.slice(i, i + needle.length) !== needle) {
      i += 1;
      continue;
    }
    let hostStart = i;
    while (hostStart > 0 && /[a-zA-Z0-9._%-]/.test(scan[hostStart - 1]!)) hostStart -= 1;
    if (hostStart > 0 && /[a-zA-Z0-9/:._%-]/.test(scan[hostStart - 1]!)) {
      i += needle.length;
      continue;
    }
    let hostEnd = i + needle.length;
    while (hostEnd < scan.length && scan[hostEnd] === '.') hostEnd += 1;
    if (hostEnd < scan.length && scan[hostEnd] === ':') {
      let portEnd = hostEnd + 1;
      while (portEnd < scan.length && /[0-9]/.test(scan[portEnd]!)) portEnd += 1;
      if (portEnd > hostEnd + 1) hostEnd = portEnd;
    }
    const host = scan.slice(hostStart, hostEnd);
    if (classifyHost(extractHostRaw(host)) !== 'xhs') {
      i += needle.length;
      continue;
    }
    if (hostEnd >= scan.length || !'/?#'.includes(scan[hostEnd]!)) {
      i += needle.length;
      continue;
    }
    const rawHostStart = normMap ? (normMap[hostStart]?.start ?? raw.length) : hostStart;
    if (rawHostStart >= raw.length) {
      i += needle.length;
      continue;
    }
    const [suffixStart, rawEnd] = scanUrlEnd(
      raw,
      rawHostStart,
      quoteTerminatorBefore(raw, rawHostStart),
    );
    if (suffixStart <= rawHostStart) {
      i += needle.length;
      continue;
    }
    const candidate = raw.slice(rawHostStart, suffixStart);
    const suffix = raw.slice(suffixStart, rawEnd);
    const withScheme = `https://${candidate}`;
    const cleaned = cleanCandidateWithLayers(withScheme, depth + 1);
    if (cleaned === null) {
      i = Math.max(i + needle.length, resumeIndex(suffixStart));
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
    i = Math.max(i + needle.length, resumeIndex(suffixStart));
  }
  if (!changed) return raw;
  out += raw.slice(cursor);
  return out;
}

function findDelimiterSpanMapped(raw: string, delims: Set<string>): ByteSpan | null {
  if (!raw) return null;
  const literal = findRawDelimiterOutsideEntities(raw, delims);
  const searchLen = literal !== null ? literal : raw.length;
  const search = raw.slice(0, searchLen);
  let best: ByteSpan | null = null;
  if (
    search.includes('%') ||
    search.includes('&') ||
    (literal === null && search.includes(';'))
  ) {
    const [layers, steps] = decodeLayers(search, 24);
    const hitsByLayer: ByteSpan[][] = [];
    for (const layer of layers) {
      const hits: ByteSpan[] = [];
      let index = 0;
      while (index < layer.length) {
        if (layer[index] === '&') {
          const entity = htmlEntityAt(layer, index);
          if (entity) {
            index += entity[1];
            continue;
          }
        }
        const code = layer.codePointAt(index)!;
        const ch = String.fromCodePoint(code);
        if (delims.has(ch)) {
          hits.push({ start: index, end: index + ch.length });
          break;
        }
        index += ch.length;
      }
      hitsByLayer.push(hits);
    }
    if (hitsByLayer.some((hits) => hits.length > 0)) {
      const mapped = mapLayerSpansToRaw(layers, steps, hitsByLayer);
      for (const span of mapped) {
        if (
          span.start < span.end &&
          (best === null ||
            span.start < best.start ||
            (span.start === best.start && span.end > best.end))
        ) {
          best = span;
        }
      }
    }
  }
  if (literal !== null) {
    const ch = String.fromCodePoint(raw.codePointAt(literal)!);
    const litSpan = { start: literal, end: literal + ch.length };
    if (best === null || litSpan.start < best.start) return litSpan;
  }
  return best;
}

function splitRawUrlPrefix(candidate: string): [string, string] | null {
  if (candidate.startsWith('//')) return ['//', candidate.slice(2)];
  const lower = candidate.toLowerCase();
  if (lower.startsWith('https:/') && !lower.startsWith('https://')) {
    return [candidate.slice(0, 7), candidate.slice(7)];
  }
  if (lower.startsWith('http:/') && !lower.startsWith('http://')) {
    return [candidate.slice(0, 6), candidate.slice(6)];
  }
  const pos = candidate.indexOf('//');
  if (pos > 0 && pos <= 48) {
    const schemeRaw = candidate.slice(0, pos);
    let decoded = decodeHtmlEntitiesLite(schemeRaw);
    for (let i = 0; i < 4; i += 1) {
      const next = percentDecodeOnce(decoded);
      if (next === decoded) break;
      decoded = next;
    }
    const scheme = decoded.endsWith(':') ? decoded.slice(0, -1) : decoded;
    if (/^[a-zA-Z][a-zA-Z0-9+.-]*$/.test(scheme)) {
      return [candidate.slice(0, pos + 2), candidate.slice(pos + 2)];
    }
  }
  const single = candidate.indexOf(':/');
  if (single > 0 && single <= 48) {
    const schemeRaw = candidate.slice(0, single);
    let decoded = decodeHtmlEntitiesLite(schemeRaw);
    for (let i = 0; i < 4; i += 1) {
      const next = percentDecodeOnce(decoded);
      if (next === decoded) break;
      decoded = next;
    }
    if (/^[a-zA-Z][a-zA-Z0-9+.-]*$/.test(decoded)) {
      return [candidate.slice(0, single + 2), candidate.slice(single + 2)];
    }
  }
  return null;
}

function cleanUrlCandidate(candidateRaw: string, depth: number): string | null {
  if (!candidateRaw.trim() || depth > 30) return null;
  const split = splitRawUrlPrefix(candidateRaw);
  if (!split) return null;
  const [prefix, rest] = split;
  const backslash = String.fromCharCode(92);
  const authorityEnd =
    findDelimiterSpanMapped(rest, new Set(['/', '?', '#', backslash]))?.start ?? rest.length;
  const authority = rest.slice(0, authorityEnd);
  const hostClass = classifyHost(extractHostRaw(authority));
  const isXhs = hostClass === 'xhs';
  const afterAuthority = rest.slice(authorityEnd);
  const fragmentSpan = findDelimiterSpanMapped(afterAuthority, new Set(['#']));
  const beforeFragment = fragmentSpan
    ? afterAuthority.slice(0, fragmentSpan.start)
    : afterAuthority;
  const fragmentDelim = fragmentSpan
    ? afterAuthority.slice(fragmentSpan.start, fragmentSpan.end)
    : null;
  const fragment = fragmentSpan ? afterAuthority.slice(fragmentSpan.end) : null;
  const querySpan = findDelimiterSpanMapped(beforeFragment, new Set(['?']));
  const path = querySpan ? beforeFragment.slice(0, querySpan.start) : beforeFragment;
  const queryDelim = querySpan
    ? beforeFragment.slice(querySpan.start, querySpan.end)
    : null;
  const query = querySpan ? beforeFragment.slice(querySpan.end) : null;
  const pathMentions = !!path && textMentionsXhsUrl(path);
  const pathDropMode: ParamDropMode = isXhs
    ? 'tracking'
    : hostClass === 'uncertain'
      ? 'sensitive'
      : 'none';
  let cleanedPath = path;
  let changed = false;
  if (path) {
    if (pathDropMode !== 'none') {
      const [paramCleaned, paramChanged] = scrubQueryParts(path, pathDropMode, depth + 1);
      if (paramChanged) {
        cleanedPath = paramCleaned;
        changed = true;
      }
    }
    const direct = scrubXhsUrlTextDepth(cleanedPath, depth + 1);
    if (direct !== cleanedPath) {
      cleanedPath = direct;
      changed = true;
    }
    const layered = scrubLayeredPercentUrls(cleanedPath, depth + 1);
    if (layered !== cleanedPath) {
      cleanedPath = layered;
      changed = true;
    }
  }
  const dropMode: ParamDropMode = isXhs
    ? 'tracking'
    : hostClass === 'uncertain'
      ? 'sensitive'
      : pathMentions
        ? 'sensitive'
        : 'none';
  const cleanedQuery =
    query === null
      ? null
      : (() => {
          const [cleaned, partChanged] = scrubQueryParts(query, dropMode, depth + 1);
          changed = changed || partChanged;
          return partChanged ? cleaned : query;
        })();
  const cleanedFragment =
    fragment === null
      ? null
      : (() => {
          const [cleaned, partChanged] = scrubQueryParts(fragment, dropMode, depth + 1);
          changed = changed || partChanged;
          return partChanged ? cleaned : fragment;
        })();
  if (!changed) return null;
  let out = prefix + authority + cleanedPath;
  if (cleanedQuery) out += (queryDelim ?? '?') + cleanedQuery;
  if (cleanedFragment) out += (fragmentDelim ?? '#') + cleanedFragment;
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

function cleanCandidateWithLayers(candidateRaw: string, depth: number): string | null {
  if (!candidateRaw.trim() || depth > 30) return null;
  const decodedEntities = decodeHtmlEntitiesLite(candidateRaw);
  const lower = decodedEntities.toLowerCase();
  if (
    decodedEntities.startsWith('//') ||
    lower.startsWith('http://') ||
    lower.startsWith('https://') ||
    lower.startsWith('http:/') ||
    lower.startsWith('https:/') ||
    lower.startsWith('http%3a//') ||
    lower.startsWith('https%3a//')
  ) {
    return cleanUrlCandidate(candidateRaw, depth);
  }
  const layered = scrubLayeredPercentUrls(candidateRaw, depth + 1);
  if (layered !== candidateRaw) return layered;
  if (candidateRaw.includes('%') || candidateRaw.includes('&')) {
    return cleanUrlCandidate(candidateRaw, depth);
  }
  return null;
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

function scrubXhsUrlTextDepth(raw: string, depth: number): string {
  if (!raw || depth > 30) return raw;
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
      const [suffixStart, rawEnd] = scanUrlEnd(raw, start, quoteTerminatorBefore(raw, start));
      const candidate = raw.slice(start, suffixStart);
      const suffix = raw.slice(suffixStart, rawEnd);
      const cleaned = cleanCandidateWithLayers(candidate, depth + 1);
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
    const [suffixStart, rawEnd] = scanUrlEnd(raw, start, quoteTerminatorBefore(raw, start));
    const candidate = raw.slice(start, suffixStart);
    const suffix = raw.slice(suffixStart, rawEnd);
    const cleaned = cleanCandidateWithLayers(candidate, depth + 1);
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
export function scrubXhsUrlText(raw: string): string {
  let cleaned = raw;
  if (cleaned.includes('\\')) cleaned = scrubEscapedUrls(cleaned, 0);
  cleaned = scrubXhsUrlTextDepth(cleaned, 0);
  cleaned = scrubEncodedCandidatesTop(cleaned, 0);
  cleaned = scrubBareXhsHostsTop(cleaned, 0);
  if (cleaned.includes('\\')) cleaned = scrubEscapedUrls(cleaned, 0);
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
