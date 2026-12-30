/**
 * 小红书 URL 去敏：剥离 xsec_token / xsec_source 等分享令牌与跟踪参数，
 * 保留可识别笔记的规范路径（如 `https://www.xiaohongshu.com/explore/<noteId>`）。
 *
 * 正文提取、瀑布流卡片、快照链接与下载清单共用这一入口，避免同一 token 从不同路径落盘。
 */
const XHS_HOST_RE = /(^|\.)xiaohongshu\.com$/i;
const XHS_NOTE_PATH_RE =
  /^\/(?:explore\/[0-9a-f]{16,32}|discovery\/item\/[0-9a-f]{16,32}|user\/profile\/[^/]+\/[0-9a-f]{16,32})\/?$/i;
const XHS_TRACKING_PARAM_RE =
  /^(?:xsec(?:_[a-z0-9]+)?|utm_[a-z0-9_]+|share.*|appuid|apptime|app_share.*|feature|channel_type|parent_page_channel_type|author_share|red_?id|xhsshare|track_id|source|type|from|token|.*_token)$/i;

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
      if (XHS_TRACKING_PARAM_RE.test(key)) url.searchParams.delete(key);
    }
    url.hash = '';
    if (XHS_NOTE_PATH_RE.test(url.pathname)) url.search = '';
    return url.href;
  } catch {
    return value;
  }
}

const URL_SUFFIX_CHARS = new Set(['.', ',', '!', '?', ';', ':', '_', '~', '*']);
const SCHEME_COLONS = ['&#x3a;', '&colon;', '&#58;', '&#x3a', '&#58', '%3a', ':'];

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
    .replace(/&(colon|quest|amp|quot|apos|lt|gt);/gi, (m, name: string) => {
      const map: Record<string, string> = {
        colon: ':',
        quest: '?',
        amp: '&',
        quot: '"',
        apos: "'",
        lt: '<',
        gt: '>',
      };
      return map[name.toLowerCase()] ?? m;
    });
}

function percentDecodeOnce(input: string): string {
  return input.replace(/%([0-9a-fA-F]{2})/g, (_m, hex: string) =>
    String.fromCharCode(parseInt(hex, 16)),
  );
}

function percentEncodeComponent(input: string): string {
  return encodeURIComponent(input).replace(
    /[!'()*]/g,
    (ch) => `%${ch.charCodeAt(0).toString(16).toUpperCase()}`,
  );
}

function decodePercentLayers(input: string, maxLayers: number): [string, number] {
  let current = input;
  let layers = 0;
  while (layers < maxLayers) {
    const decoded = percentDecodeOnce(current);
    if (decoded === current) break;
    current = decoded;
    layers += 1;
  }
  return [current, layers];
}

function isProtocolRelativeBoundary(prev: string): boolean {
  return !/[a-zA-Z0-9._/%-]/.test(prev);
}

function candidateStartBeforeSlashes(raw: string, slashPos: number): number | null {
  const before = raw.slice(0, slashPos);
  const lower = before.toLowerCase();
  for (const colon of SCHEME_COLONS) {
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
  if (slashPos === 0 || isProtocolRelativeBoundary(raw[slashPos - 1]!)) return slashPos;
  return null;
}

function startsEntityDelimiter(lowerTail: string): boolean {
  return (
    lowerTail.startsWith('&quot;') ||
    lowerTail.startsWith('&apos;') ||
    lowerTail.startsWith('&lt;') ||
    lowerTail.startsWith('&gt;') ||
    lowerTail.startsWith('&#34') ||
    lowerTail.startsWith('&#39')
  );
}

/** 扫描 URL 候选终点并剥离尾随标点/强调后缀（后缀原样拼回，绝不吞内容）。 */
function scanUrlEnd(raw: string, scanFrom: number): [number, number] {
  let i = Math.min(scanFrom, raw.length);
  let paren = 0;
  let bracket = 0;
  const lower = raw.toLowerCase();
  while (i < raw.length) {
    const ch = raw[i]!;
    if (/\s/.test(ch) || ['"', "'", '<', '>', '`', '\\', '{', '}', '|'].includes(ch)) {
      break;
    }
    if ('，。；、！？：）】》'.includes(ch)) break;
    if (ch === '&' && startsEntityDelimiter(lower.slice(i))) break;
    if (ch === '(') {
      paren += 1;
      i += 1;
      continue;
    }
    if (ch === ')') {
      if (paren === 0) break;
      paren -= 1;
      i += 1;
      continue;
    }
    if (ch === '[') {
      bracket += 1;
      i += 1;
      continue;
    }
    if (ch === ']') {
      if (bracket === 0) break;
      bracket -= 1;
      i += 1;
      continue;
    }
    i += 1;
  }
  const rawEnd = i;
  let suffixStart = rawEnd;
  while (suffixStart > scanFrom && URL_SUFFIX_CHARS.has(raw[suffixStart - 1]!)) {
    suffixStart -= 1;
  }
  return [suffixStart, rawEnd];
}

function scrubNestedValue(raw: string, depth: number): [string, boolean] {
  if (!raw || depth > 8) return [raw, false];
  const direct = scrubXhsUrlTextDepth(raw, depth + 1);
  if (direct !== raw) return [direct, true];
  let current = raw;
  for (let layers = 1; layers <= 4; layers += 1) {
    const decoded = percentDecodeOnce(current);
    if (decoded === current) break;
    const scrubbed = scrubXhsUrlTextDepth(decoded, depth + 1);
    if (scrubbed !== decoded) {
      let out = scrubbed;
      for (let i = 0; i < layers; i += 1) out = percentEncodeComponent(out);
      return [out, true];
    }
    current = decoded;
  }
  return [raw, false];
}

function scrubQueryParts(
  raw: string,
  dropTracking: boolean,
  depth: number,
): [string, boolean] {
  if (!raw) return ['', false];
  const kept: string[] = [];
  let changed = false;
  for (const part of raw.split('&')) {
    if (!part) {
      kept.push('');
      continue;
    }
    const eq = part.indexOf('=');
    const keyRaw = eq >= 0 ? part.slice(0, eq) : part;
    const valueRaw = eq >= 0 ? part.slice(eq + 1) : null;
    if (dropTracking) {
      const keyDecoded = percentDecodeOnce(keyRaw.trim());
      if (XHS_TRACKING_PARAM_RE.test(keyDecoded)) {
        changed = true;
        continue;
      }
    }
    const directPart = scrubXhsUrlTextDepth(part, depth + 1);
    if (directPart !== part) {
      changed = true;
      kept.push(directPart);
      continue;
    }
    if (valueRaw === null) {
      const [cleanedPart, partChanged] = scrubNestedValue(part, depth + 1);
      if (partChanged) {
        changed = true;
        kept.push(cleanedPart);
      } else {
        kept.push(part);
      }
      continue;
    }
    const [cleanedValue, valueChanged] = scrubNestedValue(valueRaw, depth + 1);
    if (valueChanged) {
      changed = true;
      kept.push(`${keyRaw}=${cleanedValue}`);
    } else {
      kept.push(part);
    }
  }
  return [kept.join('&'), changed];
}

function cleanUrlCandidate(candidateRaw: string, depth: number): string | null {
  if (!candidateRaw.trim() || depth > 10) return null;
  let decoded = decodeHtmlEntitiesLite(candidateRaw);
  decoded = decoded.replace(/^(https?)%3a\/\//i, '$1://');
  let prefix = '';
  let rest = '';
  if (decoded.startsWith('//')) {
    prefix = '//';
    rest = decoded.slice(2);
  } else {
    const schemeEnd = decoded.indexOf('://');
    if (schemeEnd < 0) return null;
    const scheme = decoded.slice(0, schemeEnd).toLowerCase();
    if (scheme !== 'http' && scheme !== 'https') return null;
    prefix = `${scheme}://`;
    rest = decoded.slice(schemeEnd + 3);
  }
  const authEndMatch = rest.match(/[/?#]/);
  const authorityEnd = authEndMatch ? authEndMatch.index! : rest.length;
  const authority = rest.slice(0, authorityEnd);
  if (!authority || /\s/.test(authority)) return null;
  const hostPart = authority.slice(authority.lastIndexOf('@') + 1);
  let host: string;
  if (hostPart.startsWith('[')) {
    const close = hostPart.indexOf(']');
    if (close < 0) return null;
    host = hostPart.slice(0, close + 1).toLowerCase();
  } else {
    host = hostPart.split(':')[0]!.toLowerCase();
  }
  if (!host || !/^[a-z0-9._\-[\]:]+$/.test(host)) return null;
  const isXhs = XHS_HOST_RE.test(host);
  const afterAuthority = rest.slice(authorityEnd);
  const hashIndex = afterAuthority.indexOf('#');
  const beforeFragment = hashIndex >= 0 ? afterAuthority.slice(0, hashIndex) : afterAuthority;
  const fragment = hashIndex >= 0 ? afterAuthority.slice(hashIndex + 1) : null;
  const queryIndex = beforeFragment.indexOf('?');
  const path = queryIndex >= 0 ? beforeFragment.slice(0, queryIndex) : beforeFragment;
  const query = queryIndex >= 0 ? beforeFragment.slice(queryIndex + 1) : null;
  let changed = false;
  const cleanedQuery =
    query === null
      ? null
      : (() => {
          const [cleaned, partChanged] = scrubQueryParts(query, isXhs, depth + 1);
          changed = changed || partChanged;
          return partChanged ? cleaned : query;
        })();
  const cleanedFragment =
    fragment === null
      ? null
      : (() => {
          const [cleaned, partChanged] = scrubQueryParts(fragment, isXhs, depth + 1);
          changed = changed || partChanged;
          return partChanged ? cleaned : fragment;
        })();
  if (!changed) return null;
  let out = prefix + authority + path;
  if (cleanedQuery) out += `?${cleanedQuery}`;
  if (cleanedFragment) out += `#${cleanedFragment}`;
  if (candidateRaw.toLowerCase().includes('&amp;')) out = out.replace(/&/g, '&amp;');
  return out;
}

function scrubXhsUrlTextDepth(raw: string, depth: number): string {
  if (!raw || depth > 12) return raw;
  const lower = raw.toLowerCase();
  let out = '';
  let cursor = 0;
  while (cursor < raw.length) {
    const slashRel = lower.indexOf('//', cursor);
    const pctHttp = lower.indexOf('http%3a%2f%2f', cursor);
    const pctHttps = lower.indexOf('https%3a%2f%2f', cursor);
    const pctCandidates = [pctHttp, pctHttps].filter((n) => n >= 0);
    const nextPct = pctCandidates.length ? Math.min(...pctCandidates) : -1;
    let next = -1;
    if (slashRel >= 0 && nextPct >= 0) next = Math.min(slashRel, nextPct);
    else if (slashRel >= 0) next = slashRel;
    else if (nextPct >= 0) next = nextPct;
    if (next < 0) break;
    if (next === nextPct && slashRel !== next) {
      const start = next;
      out += raw.slice(cursor, start);
      const [suffixStart, rawEnd] = scanUrlEnd(raw, start);
      const candidate = raw.slice(start, suffixStart);
      const suffix = raw.slice(suffixStart, rawEnd);
      const [decoded, layers] = decodePercentLayers(candidate, 4);
      let replacement: string | null = null;
      if (layers > 0) {
        replacement = cleanUrlCandidate(decoded, depth + 1);
        if (replacement !== null) {
          for (let i = 0; i < layers; i += 1) replacement = percentEncodeComponent(replacement);
        }
      }
      out += replacement ?? candidate;
      out += suffix;
      cursor = rawEnd;
      continue;
    }
    const slashPos = next;
    const start = candidateStartBeforeSlashes(raw, slashPos);
    if (start === null) {
      const advance = Math.min(slashPos + 2, raw.length);
      out += raw.slice(cursor, advance);
      cursor = advance;
      continue;
    }
    out += raw.slice(cursor, start);
    const [suffixStart, rawEnd] = scanUrlEnd(raw, slashPos + 2);
    const candidate = raw.slice(start, suffixStart);
    const suffix = raw.slice(suffixStart, rawEnd);
    const cleaned = cleanUrlCandidate(candidate, depth + 1);
    out += cleaned ?? candidate;
    out += suffix;
    cursor = rawEnd;
  }
  if (cursor < raw.length) out += raw.slice(cursor);
  return out;
}

/**
 * 扫描任意字符串（属性值/CSS `url(...)`/`style`/`srcset`/Markdown/HTML 文本）中的
 * 小红书公开链接与嵌套 URL：覆盖协议相对、实体/百分号编码 scheme、query/fragment、
 * 多级嵌套与 Markdown 括号/强调后缀；仅清洗 XHS 敏感参数或嵌套 URL 中的敏感参数，
 * 非 XHS 域名的合法 `xsec_token`/`utm_source` 与文末标点/强调原样保留。
 */
export function scrubXhsUrlText(raw: string): string {
  return scrubXhsUrlTextDepth(raw, 0);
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
