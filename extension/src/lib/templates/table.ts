/**
 * 通用表格模板：仅接管多级表头或带行复选框的主表，保留表头跨行跨列、
 * 行勾选初态、脚注与表前后原文；普通单层表保持原阅读流程。
 */
import {
  clampText,
  cleanText,
  pageTitleText,
  siteLine,
  type NearbyTableContext,
} from './dom';
import type { ParsedTable } from './tableParse';
import {
  MAX_TABLE_COLUMNS,
  MAX_TABLE_HEADER_CELLS,
  MAX_TABLE_HEADER_ROWS,
  MAX_TABLE_ROWS,
  MAX_TEMPLATE_CONTEXT_BLOCKS,
  MAX_TEMPLATE_FOOTNOTES,
  type TableTemplate,
} from './types';

export function extractTableTemplate(
  doc: Document,
  parsed: ParsedTable,
  ctx: NearbyTableContext,
): TableTemplate | null {
  try {
    if (!parsed.multiLevelHeader && !parsed.rowSelectable) return null;
    if (parsed.rowsOverflow) return null;
    if (parsed.headerCells.length === 0 || parsed.columns === 0 || parsed.rows.length === 0) return null;
    if (parsed.columns > MAX_TABLE_COLUMNS) return null;
    if (parsed.rows.length > MAX_TABLE_ROWS) return null;
    if (parsed.headerCells.length > MAX_TABLE_HEADER_CELLS) return null;
    if (
      parsed.headerCells.some(
        (cell) => cell.row >= MAX_TABLE_HEADER_ROWS || cell.row + cell.rowspan > MAX_TABLE_HEADER_ROWS,
      )
    ) {
      return null;
    }
    const title = cleanText(pageTitleText(doc));
    const heading = cleanText(ctx.heading || parsed.caption);
    if (!title && !heading) return null;
    const footnotes: string[] = [];
    const seen = new Set<string>();
    let footnoteOverflow = false;
    const pushFootnote = (raw: string): void => {
      if (footnoteOverflow) return;
      const text = cleanText(raw);
      if (!text || seen.has(text)) return;
      if (footnotes.length >= MAX_TEMPLATE_FOOTNOTES) {
        footnoteOverflow = true;
        return;
      }
      seen.add(text);
      footnotes.push(clampText(text, 1200));
    };
    if (parsed.caption && heading && parsed.caption !== heading && parsed.caption !== title) {
      pushFootnote(parsed.caption);
    }
    for (const note of ctx.notes) {
      pushFootnote(note);
      if (footnoteOverflow) break;
    }
    if (footnoteOverflow) return null;
    const contextBefore = ctx.before
      .map((text) => clampText(cleanText(text), 1200))
      .filter((text, index, arr) => text && arr.indexOf(text) === index);
    const contextAfter = ctx.after
      .map((text) => clampText(cleanText(text), 1200))
      .filter((text, index, arr) => text && arr.indexOf(text) === index);
    if (
      contextBefore.length > MAX_TEMPLATE_CONTEXT_BLOCKS ||
      contextAfter.length > MAX_TEMPLATE_CONTEXT_BLOCKS
    ) {
      return null;
    }
    const sourceLine = siteLine(doc);
    const normalizedHeading = heading && heading === title ? '' : heading;
    return {
      kind: 'table',
      title: clampText(title || heading, 300),
      ...(sourceLine ? { source_line: sourceLine } : {}),
      ...(normalizedHeading ? { heading: clampText(normalizedHeading, 200) } : {}),
      columns: parsed.columns,
      header_cells: parsed.headerCells.map((cell) => ({
        text: clampText(cell.text, 500),
        row: cell.row,
        col: cell.col,
        colspan: cell.colspan,
        rowspan: cell.rowspan,
      })),
      rows: parsed.rows.map((row) => ({
        cells: row.cells.map((cell) => clampText(cell, 500)),
        checked: row.checked,
      })),
      row_selectable: parsed.rowSelectable,
      footnotes,
      context_before: contextBefore,
      context_after: contextAfter,
    };
  } catch {
    return null;
  }
}
