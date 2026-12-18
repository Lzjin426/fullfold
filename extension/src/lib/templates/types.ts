/**
 * 三类网页剪藏模板的数据结构（与 Rust 核心 `ClipTemplate` 同形）。
 *
 * 所有字段都只保存原页可见/结构化的真实文本，不推断缺项；模板只是文章载荷的
 * 可选附加字段，缺失时桌面端回退普通正文与快照。
 */

export interface TemplateImage {
  url: string;
  alt?: string;
}

export interface TemplateField {
  label: string;
  value: string;
}

export interface ProductTemplate {
  kind: 'product';
  title: string;
  source_line?: string;
  subtitle?: string;
  price?: string | null;
  currency?: string;
  price_conditions: string[];
  images: TemplateImage[];
  selected_variant: TemplateField[];
  attributes: TemplateField[];
}

export interface SelectionModel {
  name: string;
  note?: string;
}

export interface SelectionRow {
  label: string;
  values: string[];
}

export interface SelectionTemplate {
  kind: 'selection';
  title: string;
  source_line?: string;
  context?: string;
  models: SelectionModel[];
  rows: SelectionRow[];
  provenance: string[];
}

export interface TableHeaderCell {
  text: string;
  row: number;
  col: number;
  colspan: number;
  rowspan: number;
}

export interface TableRow {
  cells: string[];
  checked: boolean;
}

export interface TableTemplate {
  kind: 'table';
  title: string;
  source_line?: string;
  heading?: string;
  columns: number;
  header_cells: TableHeaderCell[];
  rows: TableRow[];
  row_selectable: boolean;
  footnotes: string[];
  context_before: string[];
  context_after: string[];
}

export type ClipTemplate = ProductTemplate | SelectionTemplate | TableTemplate;

/** 模板图片候选上限：主流商品图库足够，同时避免异常页面把载荷撑大。 */
export const MAX_TEMPLATE_IMAGES = 16;
/** 单段原页文本上限（字符）：保留原句，避免异常巨型节点拖垮载荷。 */
export const MAX_TEMPLATE_TEXT = 4000;
/** 表格/选型防护上限：正常报告与对比表远低于此，避免病态页面形成无界载荷。 */
export const MAX_TABLE_ROWS = 1000;
export const MAX_TABLE_COLUMNS = 64;
export const MAX_TABLE_HEADER_CELLS = 1024;
export const MAX_TABLE_HEADER_ROWS = 32;
export const MAX_TEMPLATE_PRICE_CONDITIONS = 8;
/** 商品款式与属性条目各自上限（与核心 `MAX_TEMPLATE_FIELDS` 同步）。 */
export const MAX_TEMPLATE_FIELDS = 64;
export const MAX_SELECTION_MODELS = 500;
export const MAX_SELECTION_ROWS = 300;
/** 选型模板出处/条件段落上限（与核心 `MAX_TEMPLATE_PROVENANCE` 同步）。 */
export const MAX_TEMPLATE_PROVENANCE = 12;
/** 表格模板脚注条数上限（与核心 `MAX_TEMPLATE_FOOTNOTES` 同步）。 */
export const MAX_TEMPLATE_FOOTNOTES = 20;
/** 表格模板表前/表后原文段落各自上限（与核心 `MAX_TEMPLATE_CONTEXT_BLOCKS` 同步）。 */
export const MAX_TEMPLATE_CONTEXT_BLOCKS = 12;
