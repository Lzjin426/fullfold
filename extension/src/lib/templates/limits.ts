/**
 * 模板最终限额预检：与 Rust 核心 `ClipTemplate::validate_limits` 同口径。
 *
 * 任一字段（含 source_line、图片 alt、价格、签名 URL）或数量/网格坐标超过限额时，
 * 直接拒绝整份模板，由调用方回退普通正文与快照；这里只判断、不改写/截断任何字段，
 * 避免伪造“完整模板”或破坏签名 URL。
 */
import {
  MAX_SELECTION_MODELS,
  MAX_SELECTION_ROWS,
  MAX_TABLE_COLUMNS,
  MAX_TABLE_HEADER_CELLS,
  MAX_TABLE_HEADER_ROWS,
  MAX_TABLE_ROWS,
  MAX_TEMPLATE_CONTEXT_BLOCKS,
  MAX_TEMPLATE_FIELDS,
  MAX_TEMPLATE_FOOTNOTES,
  MAX_TEMPLATE_IMAGES,
  MAX_TEMPLATE_PRICE_CONDITIONS,
  MAX_TEMPLATE_PROVENANCE,
  MAX_TEMPLATE_TEXT,
  type ClipTemplate,
} from './types';

/** 按 Unicode 码点计数，与 Rust `str::chars().count()` 对齐。 */
function textWithinLimit(value: string): boolean {
  if (value.length <= MAX_TEMPLATE_TEXT) return true;
  let count = 0;
  for (const _ of value) {
    count += 1;
    if (count > MAX_TEMPLATE_TEXT) return false;
  }
  return true;
}

function optionalTextWithinLimit(value: string | null | undefined): boolean {
  return value === undefined || value === null || textWithinLimit(value);
}

function isUint(value: number): boolean {
  return Number.isInteger(value) && value >= 0 && value <= 0xffff_ffff;
}

export function validateTemplateLimits(template: ClipTemplate): boolean {
  if (template.kind === 'product') {
    if (template.images.length > MAX_TEMPLATE_IMAGES) return false;
    if (template.selected_variant.length > MAX_TEMPLATE_FIELDS) return false;
    if (template.attributes.length > MAX_TEMPLATE_FIELDS) return false;
    if (template.price_conditions.length > MAX_TEMPLATE_PRICE_CONDITIONS) return false;
    if (!textWithinLimit(template.title)) return false;
    if (!optionalTextWithinLimit(template.source_line)) return false;
    if (!optionalTextWithinLimit(template.subtitle)) return false;
    if (!optionalTextWithinLimit(template.price)) return false;
    if (!optionalTextWithinLimit(template.currency)) return false;
    for (const condition of template.price_conditions) {
      if (!textWithinLimit(condition)) return false;
    }
    for (const image of template.images) {
      if (!textWithinLimit(image.url)) return false;
      if (!optionalTextWithinLimit(image.alt)) return false;
    }
    for (const field of [...template.selected_variant, ...template.attributes]) {
      if (!textWithinLimit(field.label) || !textWithinLimit(field.value)) return false;
    }
    return true;
  }
  if (template.kind === 'selection') {
    if (template.models.length > MAX_SELECTION_MODELS) return false;
    if (template.rows.length > MAX_SELECTION_ROWS) return false;
    if (template.provenance.length > MAX_TEMPLATE_PROVENANCE) return false;
    if (!textWithinLimit(template.title)) return false;
    if (!optionalTextWithinLimit(template.source_line)) return false;
    if (!optionalTextWithinLimit(template.context)) return false;
    for (const model of template.models) {
      if (!textWithinLimit(model.name)) return false;
      if (!optionalTextWithinLimit(model.note)) return false;
    }
    for (const row of template.rows) {
      if (!textWithinLimit(row.label)) return false;
      if (row.values.length > MAX_SELECTION_MODELS) return false;
      for (const value of row.values) {
        if (!textWithinLimit(value)) return false;
      }
    }
    for (const item of template.provenance) {
      if (!textWithinLimit(item)) return false;
    }
    return true;
  }

  if (!isUint(template.columns) || template.columns === 0) return false;
  if (template.columns > MAX_TABLE_COLUMNS) return false;
  if (template.rows.length > MAX_TABLE_ROWS) return false;
  if (template.header_cells.length > MAX_TABLE_HEADER_CELLS) return false;
  if (template.footnotes.length > MAX_TEMPLATE_FOOTNOTES) return false;
  if (template.context_before.length > MAX_TEMPLATE_CONTEXT_BLOCKS) return false;
  if (template.context_after.length > MAX_TEMPLATE_CONTEXT_BLOCKS) return false;
  if (!textWithinLimit(template.title)) return false;
  if (!optionalTextWithinLimit(template.source_line)) return false;
  if (!optionalTextWithinLimit(template.heading)) return false;
  for (const cell of template.header_cells) {
    if (!textWithinLimit(cell.text)) return false;
    if (
      !isUint(cell.row) ||
      !isUint(cell.col) ||
      !isUint(cell.colspan) ||
      !isUint(cell.rowspan) ||
      cell.colspan === 0 ||
      cell.rowspan === 0
    ) {
      return false;
    }
    if (
      cell.col >= template.columns ||
      cell.col + cell.colspan > template.columns ||
      cell.row + cell.rowspan > MAX_TABLE_HEADER_ROWS
    ) {
      return false;
    }
  }
  for (const row of template.rows) {
    if (row.cells.length > MAX_TABLE_COLUMNS) return false;
    for (const cell of row.cells) {
      if (!textWithinLimit(cell)) return false;
    }
  }
  for (const item of [...template.footnotes, ...template.context_before, ...template.context_after]) {
    if (!textWithinLimit(item)) return false;
  }
  return true;
}
