/**
 * 选型/参数对比模板：从主对比表自适应列是型号或行是型号两种排版，
 * 保住型号、参数名里的原页单位与空格原文，缺值保留空串不猜测。
 */
import {
  clampText,
  cleanText,
  collectMetaKeywords,
  pageTitleText,
  siteLine,
  type NearbyTableContext,
} from './dom';
import type { ParsedTable } from './tableParse';
import {
  MAX_SELECTION_MODELS,
  MAX_SELECTION_ROWS,
  MAX_TEMPLATE_PROVENANCE,
  type SelectionModel,
  type SelectionRow,
  type SelectionTemplate,
} from './types';

const COMPARISON_SIGNAL_RE =
  /(?:\bcompar(?:e|ison|ing)\b|\bversus\b|\bvs\.?\b|\bwhich\b[^.!?]{0,40}\b(?:choose|best|pick|buy)\b|对比|比较|选型|选型表|参数对比|规格对比|选购|候选型号|哪款|怎么选)/i;

const PARAM_KEYWORD_RE =
  /(?:速比|转速|扭矩|轴径|中心高|质量|重量|尺寸|功率|电压|电流|价格|容量|型号|参数|项目|规格|输入|输出|噪声|效率|防护|温度|环境|屏幕|分辨率|电池|内存|处理器|接口|材料|长度|宽度|高度|直径|厚度|时间|范围|精度|速度|流量|压力|湿度|频率|阻抗|负载|寿命|\b(?:ratio|speed|torque|shaft|height|mass|weight|size|dimensions?|power|voltage|current|price|capacity|efficiency|noise|temperature|screen|resolution|battery|memory|processor|interface|material|length|width|depth|diameter|thickness|time|range|accuracy|flow|pressure|frequency|impedance|load|life|year|type|display|touch|wireless|network|storage|folders?|buttons?|intro|release|maker|model|brand|product|manufacturer|vendor|feature|support)\b)/i;

const UNIT_RE =
  /[（(][^)）]*(?:mm|cm|kg|nm|r\/min|rpm|kw|mah|wh|hz|ppi|mp|gb|tb|lb|oz|px|ms|db|°c|℃|inch|in\b|v\b|w\b|a\b|g\b|m\b|s\b|h\b|min\b|n·m|n\s?m|%|°)[^)）]*[)）]|[°℃%]|n·m|r\/min/i;

const IDENTIFIER_HEADER_RE =
  /^(?:maker|manufacturer|brand|vendor|model(?:\s*(?:name|no\.?|number))?|product(?:\s*name)?|name|item|sku|series|device|设备|型号|型号名称|品牌|产品(?:名称)?|名称|厂家|厂商|系列|设备名称)$/i;

const FORMAT_EXPLANATION_RE =
  /\b(?:file\s+formats?|e-?book\s+formats?|most\s+notable\s+formats?|formats?\s+(?:are|used|support|for details))\b|(?:^|\s)\.[a-z0-9]{2,6}\s+is\b|(?:文件|电子书|文档)格式(?:说明|支持|如下)?/i;

/** 表格邻接的文件格式定义/说明不是选型工况或参数出处，不进入选型上下文。 */
function isFormatExplanationText(text: string): boolean {
  return FORMAT_EXPLANATION_RE.test(cleanText(text));
}

const ROW_PARAM_HEADER_RE =
  /^(?:参数|参数项|项目|规格|指标|属性|参数名|parameter|parameters|spec|specs|specification|specifications|attribute|attributes|metric|metrics|item|property)$/i;

function headerCellAt(parsed: ParsedTable, row: number, col: number) {
  return parsed.headerCells.find((cell) => cell.row === row && cell.col === col);
}

function metaCoversColumn(parsed: ParsedTable, row: number, col: number, targetCol: number): boolean {
  const cell = headerCellAt(parsed, row, col);
  return Boolean(cell && cell.col <= targetCol && targetCol < cell.col + cell.colspan);
}

function headerMainForColumn(parsed: ParsedTable, col: number): string {
  const metas = parsed.headerMeta
    .filter((meta) => metaCoversColumn(parsed, meta.row, meta.col, col))
    .sort((a, b) => a.row - b.row);
  const parts: string[] = [];
  for (const meta of metas) {
    const text = cleanText(meta.text);
    if (text && parts[parts.length - 1] !== text) parts.push(text);
  }
  if (parts.length > 0) return parts.join(' · ');
  return cleanText(parsed.headerLabels[col] ?? '');
}

function headerNoteForColumn(parsed: ParsedTable, col: number): string {
  const notes: string[] = [];
  for (const meta of parsed.headerMeta) {
    if (!meta.note || !metaCoversColumn(parsed, meta.row, meta.col, col)) continue;
    const note = cleanText(meta.note);
    if (note && !notes.includes(note)) notes.push(note);
  }
  return notes.join(' ');
}

function isParamLike(text: string): boolean {
  const value = cleanText(text);
  if (!value) return false;
  return UNIT_RE.test(value) || PARAM_KEYWORD_RE.test(value);
}

function strongModelLike(text: string): boolean {
  const value = cleanText(text);
  if (!value || value.length > 60) return false;
  if (isParamLike(value) && !/[A-Za-z]?\d{2,}/.test(value.replace(UNIT_RE, ''))) return false;
  return /\d/.test(value) || /^[A-Z][A-Z0-9._-]{1,}$/.test(value) || value.split(/\s+/).length <= 4;
}

function identifierColumnCount(labels: string[]): number {
  let count = 0;
  for (let col = 0; col < labels.length; col += 1) {
    const label = cleanText(labels[col] ?? '');
    if (!label || !IDENTIFIER_HEADER_RE.test(label)) break;
    count += 1;
  }
  return count;
}

interface BuildSelectionResult {
  data: SelectionTemplateData | null;
  overflow: boolean;
}

function buildOrientationA(parsed: ParsedTable): BuildSelectionResult {
  if (parsed.columns < 3) return { data: null, overflow: false };
  if (parsed.rowsOverflow) return { data: null, overflow: true };
  const modelCols: Array<{ col: number; model: SelectionModel }> = [];
  for (let col = 1; col < parsed.columns; col += 1) {
    const name = clampText(cleanText(headerMainForColumn(parsed, col)), 120);
    if (!name) continue;
    const note = clampText(headerNoteForColumn(parsed, col), 80);
    const model: SelectionModel = note ? { name, note } : { name };
    modelCols.push({ col, model });
  }
  if (modelCols.length < 2) return { data: null, overflow: false };
  if (modelCols.length > MAX_SELECTION_MODELS) return { data: null, overflow: true };
  const rows: SelectionRow[] = [];
  for (const source of parsed.rows) {
    const label = clampText(cleanText(source.cells[0] ?? ''), 200);
    if (!label) continue;
    if (rows.length >= MAX_SELECTION_ROWS) return { data: null, overflow: true };
    const values = modelCols.map(({ col }) => clampText(cleanText(source.cells[col] ?? ''), 300));
    rows.push({ label, values });
  }
  if (rows.length < 2) return { data: null, overflow: false };
  return {
    data: { models: modelCols.map((entry) => entry.model), rows },
    overflow: false,
  };
}

function buildOrientationB(parsed: ParsedTable, idCols: number): BuildSelectionResult {
  if (idCols < 1 || idCols >= parsed.columns - 1) return { data: null, overflow: false };
  if (parsed.rowsOverflow) return { data: null, overflow: true };
  const paramCols: Array<{ col: number; label: string }> = [];
  for (let col = idCols; col < parsed.columns; col += 1) {
    const label = clampText(cleanText(headerMainForColumn(parsed, col)), 200);
    if (label) paramCols.push({ col, label });
  }
  if (paramCols.length < 2) return { data: null, overflow: false };
  if (paramCols.length > MAX_SELECTION_ROWS) return { data: null, overflow: true };
  const modelRows: Array<{ source: ParsedTable['rows'][number]; name: string }> = [];
  for (const source of parsed.rows) {
    const parts: string[] = [];
    for (let col = 0; col < idCols; col += 1) {
      const value = cleanText(source.cells[col] ?? '');
      if (value && !parts.includes(value)) parts.push(value);
    }
    const name = clampText(parts.join(' · '), 160);
    if (!name) continue;
    if (modelRows.length >= MAX_SELECTION_MODELS) return { data: null, overflow: true };
    modelRows.push({ source, name });
  }
  if (modelRows.length < 2) return { data: null, overflow: false };
  const rows: SelectionRow[] = paramCols.map(({ col, label }) => ({
    label,
    values: modelRows.map(({ source }) => clampText(cleanText(source.cells[col] ?? ''), 300)),
  }));
  if (rows.length < 2) return { data: null, overflow: false };
  return {
    data: {
      models: modelRows.map(({ name }) => ({ name })),
      rows,
    },
    overflow: false,
  };
}

interface SelectionTemplateData {
  models: SelectionModel[];
  rows: SelectionRow[];
}

export function hasComparisonSignal(
  doc: Document,
  parsed: ParsedTable,
  ctx: NearbyTableContext,
): boolean {
  const parts = [
    collectMetaKeywords(doc),
    pageTitleText(doc),
    parsed.caption,
    ctx.heading,
    ctx.before[0] ?? '',
  ];
  return COMPARISON_SIGNAL_RE.test(parts.join(' '));
}

/** 单表方向的公开判定（供单测与调试脚本直接验证）。 */
export function detectSelectionLayout(parsed: ParsedTable): 'columns' | 'rows' | null {
  if (parsed.columns < 3 || parsed.rows.length < 2) return null;
  const labels = Array.from({ length: parsed.columns }, (_, col) => headerMainForColumn(parsed, col));
  const firstLabel = cleanText(labels[0] ?? '');
  const idCols = identifierColumnCount(labels);
  const bodyFirstColParam = parsed.rows.filter((row) => isParamLike(row.cells[0] ?? '')).length;
  const bodyFirstColModel = parsed.rows.filter((row) => strongModelLike(row.cells[0] ?? '')).length;
  const headerModels = labels.slice(1).filter((label) => strongModelLike(label)).length;
  const headerParams = labels.slice(1).filter((label) => isParamLike(label)).length;
  // 首列表头可能是「产品/Product」这类泛称，但表体首列是价格/重量等参数名时，
  // 这是「列是型号」的对比表，不能提前按方向 B 转置。
  const bodyLooksParam = bodyFirstColParam > bodyFirstColModel;

  // 明确的首列标识列（型号/品牌/Maker/Model）：行是型号，列是参数。
  if (
    idCols >= 1 &&
    idCols < parsed.columns - 1 &&
    !ROW_PARAM_HEADER_RE.test(firstLabel) &&
    !bodyLooksParam
  ) {
    const b = buildOrientationB(parsed, idCols);
    if (b.data) return 'rows';
    if (b.overflow) return null;
  }
  if (ROW_PARAM_HEADER_RE.test(firstLabel) || !firstLabel) {
    const a = buildOrientationA(parsed);
    return a.data ? 'columns' : null;
  }
  if (headerModels > headerParams && (headerModels > 0 || bodyFirstColParam > 0)) {
    const a = buildOrientationA(parsed);
    return a.data ? 'columns' : null;
  }
  if (isParamLike(labels[0] ?? '') || bodyFirstColParam >= bodyFirstColModel) {
    const a = buildOrientationA(parsed);
    if (a.data) return 'columns';
    if (a.overflow) return null;
  }
  if (idCols >= 1) {
    const b = buildOrientationB(parsed, idCols);
    if (b.data) return 'rows';
  }
  return null;
}

export function extractSelectionTemplate(
  doc: Document,
  parsed: ParsedTable,
  ctx: NearbyTableContext,
): SelectionTemplate | null {
  try {
    if (parsed.rowSelectable || parsed.rowsOverflow) return null;
    if (!hasComparisonSignal(doc, parsed, ctx)) return null;
    const layout = detectSelectionLayout(parsed);
    if (!layout) return null;
    let built: BuildSelectionResult;
    if (layout === 'columns') {
      built = buildOrientationA(parsed);
    } else {
      const labels = Array.from({ length: parsed.columns }, (_, col) => headerMainForColumn(parsed, col));
      const idCols = identifierColumnCount(labels);
      built = buildOrientationB(parsed, idCols);
    }
    if (built.overflow || !built.data) return null;
    const data = built.data;
    if (data.models.length < 2 || data.rows.length < 2) return null;
    // 至少有一个真实值，避免把纯占位/空壳表当成选型模板。
    if (!data.rows.some((row) => row.values.some((value) => cleanText(value).length > 0))) return null;
    const title = cleanText(pageTitleText(doc));
    if (!title) return null;
    const context = cleanText(
      ctx.before.find((block) => !isFormatExplanationText(block)) ?? '',
    );
    const provenanceSeen = new Set<string>();
    const provenance: string[] = [];
    const pushProv = (raw: string): void => {
      const text = cleanText(raw);
      if (!text || text === context || provenanceSeen.has(text) || isFormatExplanationText(text)) return;
      provenanceSeen.add(text);
      provenance.push(text);
    };
    if (ctx.caption && ctx.caption !== title && ctx.caption !== ctx.heading) pushProv(ctx.caption);
    for (const note of ctx.notes) pushProv(note);
    for (const after of ctx.after) pushProv(after);
    for (const before of ctx.before.slice(1)) pushProv(before);
    if (provenance.length > MAX_TEMPLATE_PROVENANCE) return null;
    const sourceLine = siteLine(doc);
    return {
      kind: 'selection',
      title: clampText(title, 300),
      ...(sourceLine ? { source_line: sourceLine } : {}),
      ...(context ? { context: clampText(context, 1200) } : {}),
      models: data.models,
      rows: data.rows,
      provenance,
    };
  } catch {
    return null;
  }
}
