/**
 * HTML 表格的只读网格解析：保留多级表头的原始 rowspan/colspan 坐标、
 * 展开数据行单元格，并识别行复选框初态。
 */
import {
  blockText,
  clampText,
  classIdHint,
  cleanText,
  closestNoise,
  elementText,
  isElementHidden,
  tagOf,
} from './dom';
import { MAX_TABLE_COLUMNS, MAX_TABLE_ROWS, type TableHeaderCell } from './types';

export interface ParsedTableRow {
  cells: string[];
  checked: boolean;
  hasCheckbox: boolean;
  rowText: string;
}

export interface ParsedTableHeaderMeta {
  row: number;
  col: number;
  text: string;
  note: string;
}

export interface ParsedTable {
  table: HTMLTableElement;
  headerCells: TableHeaderCell[];
  headerMeta: ParsedTableHeaderMeta[];
  headerLabels: string[];
  headerRowCount: number;
  columns: number;
  rows: ParsedTableRow[];
  /** 非空数据行超过 MAX_TABLE_ROWS；提取层据此整体回退，不静默截断。 */
  rowsOverflow: boolean;
  rowSelectable: boolean;
  multiLevelHeader: boolean;
  caption: string;
}

function parseSpan(raw: string | null, fallback: number, max: number): number {
  if (!raw) return fallback;
  const parsed = Number.parseInt(raw, 10);
  if (!Number.isFinite(parsed) || parsed < 1) return fallback;
  return Math.min(parsed, max);
}

function directCellElements(row: Element): Element[] {
  return Array.from(row.children).filter((child) => {
    const tag = tagOf(child);
    return tag === 'td' || tag === 'th';
  });
}

function rowCheckboxState(row: Element): { hasCheckbox: boolean; checked: boolean } {
  let hasCheckbox = false;
  let checked = false;
  for (const input of Array.from(row.querySelectorAll('input'))) {
    if ((input.getAttribute('type') ?? '').toLowerCase() !== 'checkbox') continue;
    hasCheckbox = true;
    const inputEl = input as HTMLInputElement;
    if (inputEl.checked || input.hasAttribute('checked')) checked = true;
  }
  return { hasCheckbox, checked };
}

function headerCellTexts(cell: Element): { full: string; main: string; note: string } {
  // 跳过内嵌 <style>/<script> 文本，避免 MediaWiki 等表格的模板样式污染表头文字。
  const full = cleanText(blockText(cell));
  const smalls: string[] = [];
  for (const small of Array.from(cell.querySelectorAll('small'))) {
    const text = cleanText(blockText(small));
    if (text && !smalls.includes(text)) smalls.push(text);
  }
  if (smalls.length === 0) return { full, main: full, note: '' };
  let main = full;
  for (const note of smalls) {
    if (main.endsWith(note)) main = main.slice(0, -note.length).trim();
    else if (main.startsWith(note)) main = main.slice(note.length).trim();
    else main = main.split(note).join(' ').trim();
  }
  main = cleanText(main);
  return { full, main: main || full, note: smalls.join(' ') };
}

function tableRowsBySection(table: HTMLTableElement): {
  thead: HTMLTableRowElement[];
  body: HTMLTableRowElement[];
  tfoot: HTMLTableRowElement[];
} {
  const thead: HTMLTableRowElement[] = [];
  const body: HTMLTableRowElement[] = [];
  const tfoot: HTMLTableRowElement[] = [];
  let sawSection = false;
  for (const child of Array.from(table.children)) {
    const tag = tagOf(child);
    if (tag !== 'thead' && tag !== 'tbody' && tag !== 'tfoot') continue;
    sawSection = true;
    const target = tag === 'thead' ? thead : tag === 'tfoot' ? tfoot : body;
    for (const row of Array.from(child.children)) {
      if (tagOf(row) === 'tr') target.push(row as HTMLTableRowElement);
    }
  }
  if (sawSection) return { thead, body, tfoot };
  for (const child of Array.from(table.children)) {
    if (tagOf(child) === 'tr') body.push(child as HTMLTableRowElement);
  }
  return { thead, body, tfoot };
}

function captionText(table: Element): string {
  for (const child of Array.from(table.children)) {
    if (tagOf(child) === 'caption') return cleanText(elementText(child));
  }
  return '';
}

interface HeaderRowProfile {
  cellCount: number;
  texts: string[];
}

function comparableHeaderCellText(cell: Element): string {
  // 主文本用于重复表头匹配；<small> 里的附注差异（如“已收藏”）不参与比较，
  // 但主文本中的单位/括号等有意义字符完整保留。
  return cleanText(headerCellTexts(cell).main).replace(/\s+/g, ' ').toLowerCase();
}

function headerRowProfile(row: Element): HeaderRowProfile {
  const cells = directCellElements(row);
  return { cellCount: cells.length, texts: cells.map(comparableHeaderCellText) };
}

/**
 * 只把与某行表头高度重合（同列数、首格一致、绝大多数文字一致）的全 th 行当作重复表头；
 * 全 th 的合法数据行即使位于 tbody 也原样保留。真实宽表（如 Wikipedia）末行表头可能
 * 有极少数缩写差异，因此长表头允许少量单元格不同。
 */
function matchesRepeatedHeaderRow(row: Element, profiles: HeaderRowProfile[]): boolean {
  const cells = directCellElements(row);
  if (cells.length === 0 || !cells.every((cell) => tagOf(cell) === 'th')) return false;
  const texts = cells.map(comparableHeaderCellText);
  const required = cells.length <= 5 ? cells.length : Math.ceil(cells.length * 0.85);
  for (const profile of profiles) {
    if (profile.cellCount !== cells.length) continue;
    if (!profile.texts.some((text) => text.length > 0)) continue;
    if (profile.texts[0] !== texts[0]) continue;
    let matches = 0;
    for (let i = 0; i < texts.length; i += 1) {
      if (texts[i] === profile.texts[i]) matches += 1;
    }
    if (matches >= required) return true;
  }
  return false;
}

/** 解析单张表；没有表头或有效行时返回 `null`。 */
export function parseTableDom(table: HTMLTableElement): ParsedTable | null {
  const sections = tableRowsBySection(table);
  let headerTrs = sections.thead.slice();
  let bodyTrs = sections.body.slice();
  if (headerTrs.length === 0) {
    let headerCount = 0;
    while (headerCount < bodyTrs.length) {
      const cells = directCellElements(bodyTrs[headerCount]);
      if (cells.length === 0) break;
      if (!cells.every((cell) => tagOf(cell) === 'th')) break;
      headerCount += 1;
    }
    if (headerCount > 0) {
      headerTrs = bodyTrs.slice(0, headerCount);
      bodyTrs = bodyTrs.slice(headerCount);
    }
  }
  if (headerTrs.length === 0) return null;
  // 全部行都用 thead 承载却没有任何 body 行的表不构成可读数据表。
  if (bodyTrs.every((row) => directCellElements(row).length === 0)) return null;
  // 有些页面在 tbody 末尾重复一遍表头（如可滚动宽表）；只剔除真正匹配表头的全 th 行。
  const headerProfiles = headerTrs.map(headerRowProfile);
  bodyTrs = bodyTrs.filter((row) => {
    const cells = directCellElements(row);
    if (cells.length === 0) return false;
    return !matchesRepeatedHeaderRow(row, headerProfiles);
  });

  const headerRowCount = headerTrs.length;
  const headerCells: TableHeaderCell[] = [];
  const headerMeta: ParsedTableHeaderMeta[] = [];
  const headerOccupied = new Map<string, boolean>();
  let columns = 0;
  let spannedHeader = false;
  for (let r = 0; r < headerRowCount; r += 1) {
    let c = 0;
    for (const cell of directCellElements(headerTrs[r])) {
      while (headerOccupied.has(`${r},${c}`)) c += 1;
      const rawColspan = parseSpan(cell.getAttribute('colspan'), 1, MAX_TABLE_COLUMNS);
      const rawRowspan = parseSpan(cell.getAttribute('rowspan'), 1, 100);
      if (rawColspan > 1 || rawRowspan > 1) spannedHeader = true;
      const colspan = rawColspan;
      const rowspan = Math.min(rawRowspan, Math.max(1, headerRowCount - r));
      const { full, main, note } = headerCellTexts(cell);
      const text = clampText(full, 400);
      headerCells.push({ text, row: r, col: c, colspan, rowspan });
      headerMeta.push({ row: r, col: c, text: clampText(main, 400), note: clampText(note, 120) });
      for (let rr = r; rr < r + rowspan; rr += 1) {
        for (let cc = c; cc < c + colspan; cc += 1) {
          headerOccupied.set(`${rr},${cc}`, true);
        }
      }
      c += colspan;
      if (c > columns) columns = c;
    }
  }
  if (headerCells.length === 0 || columns === 0) return null;

  const headerLabels: string[] = [];
  for (let col = 0; col < columns; col += 1) {
    const parts: string[] = [];
    const covering = headerCells
      .filter((cell) => cell.col <= col && col < cell.col + cell.colspan)
      .sort((a, b) => a.row - b.row);
    for (const cell of covering) {
      const text = cleanText(cell.text);
      if (text && parts[parts.length - 1] !== text) parts.push(text);
    }
    headerLabels.push(clampText(parts.join(' · '), 500));
  }

  // 先按占用网格记录每个数据行单元格的锚点，再铺平成固定列数的字符串矩阵。
  const bodyOccupied = new Map<string, string>();
  const entriesByRow: Array<Array<{ col: number; text: string }>> = bodyTrs.map(() => []);
  let bodyWidth = columns;
  for (let r = 0; r < bodyTrs.length; r += 1) {
    let c = 0;
    for (const cell of directCellElements(bodyTrs[r])) {
      while (bodyOccupied.has(`${r},${c}`)) c += 1;
      const colspan = parseSpan(cell.getAttribute('colspan'), 1, MAX_TABLE_COLUMNS);
      const rawRowspan = parseSpan(cell.getAttribute('rowspan'), 1, 100);
      const rowspan = Math.min(rawRowspan, Math.max(1, bodyTrs.length - r));
      const text = clampText(cleanText(elementText(cell)), 500);
      entriesByRow[r].push({ col: c, text });
      for (let rr = r; rr < r + rowspan; rr += 1) {
        for (let cc = c; cc < c + colspan; cc += 1) {
          bodyOccupied.set(`${rr},${cc}`, text);
        }
      }
      c += colspan;
      if (c > bodyWidth) bodyWidth = c;
    }
  }
  const totalColumns = Math.max(columns, bodyWidth);
  if (totalColumns === 0) return null;

  const rows: ParsedTableRow[] = [];
  let rowsOverflow = false;
  for (let r = 0; r < bodyTrs.length; r += 1) {
    const tr = bodyTrs[r];
    if (directCellElements(tr).length === 0) continue;
    const cells: string[] = [];
    for (let c = 0; c < totalColumns; c += 1) cells.push(bodyOccupied.get(`${r},${c}`) ?? '');
    const { hasCheckbox, checked } = rowCheckboxState(tr);
    const rowText = cleanText(cells.join(' '));
    if (!rowText && !hasCheckbox) continue;
    if (rows.length >= MAX_TABLE_ROWS) {
      rowsOverflow = true;
      break;
    }
    rows.push({ cells, checked, hasCheckbox, rowText });
  }
  if (rows.length === 0) return null;

  return {
    table,
    headerCells,
    headerMeta,
    headerLabels,
    headerRowCount,
    columns: totalColumns,
    rows,
    rowsOverflow,
    rowSelectable: rows.some((row) => row.hasCheckbox),
    multiLevelHeader: headerRowCount > 1 || spannedHeader,
    caption: captionText(table),
  };
}

function isLayoutOrNoiseTable(table: HTMLTableElement): boolean {
  if (isElementHidden(table) || closestNoise(table)) return true;
  const role = (table.getAttribute('role') ?? '').toLowerCase();
  if (role === 'presentation' || role === 'none' || role === 'navigation') return true;
  if (table.parentElement?.closest('table')) return true;
  const hint = classIdHint(table);
  if (/(?:^|[-_\s])(?:navbox|infobox|ambox|metadata|layout|calendar|footer|sidebar)(?:[-_\s]|$)/i.test(hint)) {
    return true;
  }
  return false;
}

function estimateTableScore(table: HTMLTableElement): number {
  const rows = Array.from(table.querySelectorAll('tr')).filter((row) => row.closest('table') === table);
  if (rows.length < 2) return 0;
  let maxCols = 0;
  for (const row of rows) {
    let cols = 0;
    for (const cell of directCellElements(row)) {
      cols += parseSpan(cell.getAttribute('colspan'), 1, MAX_TABLE_COLUMNS);
    }
    if (cols > maxCols) maxCols = cols;
  }
  if (maxCols < 2) return 0;
  return rows.length * maxCols;
}

/**
 * 主内容区面积最大的可见非布局表：模板只接管它，避免侧栏/小表劫持页面正文。
 */
export function findPrimaryTable(doc: Document): HTMLTableElement | null {
  let best: HTMLTableElement | null = null;
  let bestScore = 0;
  for (const el of Array.from(doc.querySelectorAll('table'))) {
    const table = el as HTMLTableElement;
    if (isLayoutOrNoiseTable(table)) continue;
    if (table.querySelector('table')) continue;
    const score = estimateTableScore(table);
    if (score > bestScore) {
      bestScore = score;
      best = table;
    }
  }
  return best;
}

export function parsePrimaryTable(doc: Document): ParsedTable | null {
  const table = findPrimaryTable(doc);
  if (!table) return null;
  return parseTableDom(table);
}
