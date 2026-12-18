//! 三类网页剪藏模板（购物 / 选型 / 表格）的跨端契约与持久化辅助。
//!
//! 模板是文章条目可选附加数据：扩展证据不足时不发该字段，旧条目缺省为 `None`，
//! 桌面端按普通正文与快照展示。核心只负责原样持久化、按下载映射改写模板图片地址，
//! 不做任何内容猜测或补全。

#[cfg(not(target_family = "wasm"))]
use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

/// 模板里的商品图片。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateImage {
    /// 图片地址；核心入库后若已本地化会重写为 `files/...` 相对路径。
    pub url: String,
    /// 原页图片替代文本（可选）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alt: Option<String>,
}

/// 原页可见的「标签 → 值」条目。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateField {
    /// 原页标签文本。
    pub label: String,
    /// 原页选中/规格值文本。
    pub value: String,
}

/// 购物商品模板：保留主图、选中款式、剪藏时页面价与原页价格条件。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProductTemplate {
    /// 商品标题（页面主标题或结构化商品名）。
    #[serde(default)]
    pub title: String,
    /// 可选站点/商家语境。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_line: Option<String>,
    /// 可选原页简短副标题/款式摘要。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    /// 剪藏时页面可见价格原文（或结构化报价格式化）；原页未提供价格为 `null`，不推断。
    #[serde(default)]
    pub price: Option<String>,
    /// 可选 ISO 币种代码。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub currency: Option<String>,
    /// 原页优惠/价格条件文本。
    #[serde(default)]
    pub price_conditions: Vec<String>,
    /// 商品图片（按原页/结构化顺序去重）。
    #[serde(default)]
    pub images: Vec<TemplateImage>,
    /// 原页当前选中的款式控件值。
    #[serde(default)]
    pub selected_variant: Vec<TemplateField>,
    /// 原页规格属性。
    #[serde(default)]
    pub attributes: Vec<TemplateField>,
}

/// 选型模板中的候选型号。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelectionModel {
    /// 型号名称（原页表头/标识列文本）。
    #[serde(default)]
    pub name: String,
    /// 可选表头标记（如原页小字收藏标记）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// 选型模板中的一行参数。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelectionRow {
    /// 参数名（保留原页单位括号）。
    #[serde(default)]
    pub label: String,
    /// 与 [`SelectionTemplate::models`] 对齐的原页单元格值；缺失保留空串。
    #[serde(default)]
    pub values: Vec<String>,
}

/// 选型/参数对比模板。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelectionTemplate {
    /// 页面主标题。
    #[serde(default)]
    pub title: String,
    /// 可选站点/来源语境。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_line: Option<String>,
    /// 原页工况/适用条件段落。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<String>,
    /// 型号列表。
    #[serde(default)]
    pub models: Vec<SelectionModel>,
    /// 参数行列表。
    #[serde(default)]
    pub rows: Vec<SelectionRow>,
    /// 原页出处/条件/脚注文本。
    #[serde(default)]
    pub provenance: Vec<String>,
}

/// 表格模板中的一个表头单元格（绝对网格坐标，0 起算）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableHeaderCell {
    /// 原页表头文本。
    #[serde(default)]
    pub text: String,
    /// 起始行（0 起算）。
    #[serde(default)]
    pub row: u32,
    /// 起始列（0 起算）。
    #[serde(default)]
    pub col: u32,
    /// 横向跨列数（≥1）。
    #[serde(default = "default_span")]
    pub colspan: u32,
    /// 纵向跨行数（≥1）。
    #[serde(default = "default_span")]
    pub rowspan: u32,
}

fn default_span() -> u32 {
    1
}

/// 表格模板中的一行数据。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableRow {
    /// 对齐列数的单元格文本；原页空单元格保留空串。
    #[serde(default)]
    pub cells: Vec<String>,
    /// 原页行复选框的初始勾选态。
    #[serde(default)]
    pub checked: bool,
}

/// 多级表格模板：保留表头分组、行勾选初态、脚注与表前后原文。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableTemplate {
    /// 页面主标题。
    #[serde(default)]
    pub title: String,
    /// 可选站点/来源语境。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_line: Option<String>,
    /// 表格前的最近标题/题注。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heading: Option<String>,
    /// 网格列数。
    #[serde(default)]
    pub columns: u32,
    /// 绝对坐标表头单元格。
    #[serde(default)]
    pub header_cells: Vec<TableHeaderCell>,
    /// 数据行。
    #[serde(default)]
    pub rows: Vec<TableRow>,
    /// 原表是否存在行复选框。
    #[serde(default)]
    pub row_selectable: bool,
    /// 原页脚注/表注文本。
    #[serde(default)]
    pub footnotes: Vec<String>,
    /// 表前原文段落。
    #[serde(default)]
    pub context_before: Vec<String>,
    /// 表后原文段落。
    #[serde(default)]
    pub context_after: Vec<String>,
}

/// 模板内单段文本的字符上限（与扩展 `MAX_TEMPLATE_TEXT` 同步）。
pub const MAX_TEMPLATE_TEXT_CHARS: usize = 4000;
/// 商品模板图片张数上限（与扩展 `MAX_TEMPLATE_IMAGES` 同步）。
pub const MAX_TEMPLATE_IMAGES: usize = 16;
/// 商品模板价格条件条数上限（与扩展同步）。
pub const MAX_TEMPLATE_PRICE_CONDITIONS: usize = 8;
/// 商品模板款式/属性条目各自上限。
pub const MAX_TEMPLATE_FIELDS: usize = 64;
/// 选型模板候选型号上限（与扩展 `MAX_SELECTION_MODELS` 同步）。
pub const MAX_TEMPLATE_SELECTION_MODELS: usize = 500;
/// 选型模板参数行上限（与扩展 `MAX_SELECTION_ROWS` 同步）。
pub const MAX_TEMPLATE_SELECTION_ROWS: usize = 300;
/// 选型模板出处/条件段落上限。
pub const MAX_TEMPLATE_PROVENANCE: usize = 12;
/// 表格模板列数上限（与扩展 `MAX_TABLE_COLUMNS` 同步；桌面网格上限一致）。
pub const MAX_TEMPLATE_TABLE_COLUMNS: u32 = 64;
/// 表格模板数据行上限（与扩展 `MAX_TABLE_ROWS` 同步）。
pub const MAX_TEMPLATE_TABLE_ROWS: usize = 1000;
/// 表格模板表头单元格上限（与扩展 `MAX_TABLE_HEADER_CELLS` 同步）。
pub const MAX_TEMPLATE_HEADER_CELLS: usize = 1024;
/// 表格模板表头行数上限（含跨行表头的最大坐标范围）。
pub const MAX_TEMPLATE_HEADER_ROWS: u32 = 32;
/// 表格模板脚注条数上限。
pub const MAX_TEMPLATE_FOOTNOTES: usize = 20;
/// 表格模板表前/表后原文段落各自上限。
pub const MAX_TEMPLATE_CONTEXT_BLOCKS: usize = 12;

/// 模板限额/结构校验失败原因。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TemplateLimitError {
    /// 某项数量或文本长度超过上限；携带稳定的错误码。
    TooLarge(&'static str),
    /// 结构非法（例如表格列数为 0 或表头坐标越界）。
    Invalid(&'static str),
}

/// 网页剪藏模板：购物商品、选型对比或多级表格。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ClipTemplate {
    /// 购物商品模板。
    Product(ProductTemplate),
    /// 选型对比模板。
    Selection(SelectionTemplate),
    /// 多级表格模板。
    Table(TableTemplate),
}

impl ClipTemplate {
    /// 校验模板的行列/数量/文本限额与网格坐标边界。
    ///
    /// 扩展生成端与核心/桥共用同一组常量；桥与核心入库前都必须调用，
    /// 避免异常载荷把桌面渲染或持久化数据撑爆。字符数按 Unicode 标量计数。
    pub fn validate_limits(&self) -> Result<(), TemplateLimitError> {
        fn text(value: &str) -> Result<(), TemplateLimitError> {
            (value.chars().count() <= MAX_TEMPLATE_TEXT_CHARS)
                .then_some(())
                .ok_or(TemplateLimitError::TooLarge("template_text_too_large"))
        }
        fn opt_text(value: &Option<String>) -> Result<(), TemplateLimitError> {
            value.as_deref().map(text).unwrap_or(Ok(()))
        }
        match self {
            ClipTemplate::Product(product) => {
                if product.images.len() > MAX_TEMPLATE_IMAGES {
                    return Err(TemplateLimitError::TooLarge("template_too_many_images"));
                }
                if product.selected_variant.len() > MAX_TEMPLATE_FIELDS
                    || product.attributes.len() > MAX_TEMPLATE_FIELDS
                {
                    return Err(TemplateLimitError::TooLarge("template_too_many_fields"));
                }
                if product.price_conditions.len() > MAX_TEMPLATE_PRICE_CONDITIONS {
                    return Err(TemplateLimitError::TooLarge(
                        "template_too_many_price_conditions",
                    ));
                }
                text(&product.title)?;
                opt_text(&product.source_line)?;
                opt_text(&product.subtitle)?;
                opt_text(&product.price)?;
                opt_text(&product.currency)?;
                for condition in &product.price_conditions {
                    text(condition)?;
                }
                for image in &product.images {
                    text(&image.url)?;
                    opt_text(&image.alt)?;
                }
                for field in product.selected_variant.iter().chain(product.attributes.iter()) {
                    text(&field.label)?;
                    text(&field.value)?;
                }
                Ok(())
            }
            ClipTemplate::Selection(selection) => {
                if selection.models.len() > MAX_TEMPLATE_SELECTION_MODELS {
                    return Err(TemplateLimitError::TooLarge("template_too_many_models"));
                }
                if selection.rows.len() > MAX_TEMPLATE_SELECTION_ROWS {
                    return Err(TemplateLimitError::TooLarge("template_too_many_rows"));
                }
                if selection.provenance.len() > MAX_TEMPLATE_PROVENANCE {
                    return Err(TemplateLimitError::TooLarge(
                        "template_too_many_provenance",
                    ));
                }
                text(&selection.title)?;
                opt_text(&selection.source_line)?;
                opt_text(&selection.context)?;
                for model in &selection.models {
                    text(&model.name)?;
                    opt_text(&model.note)?;
                }
                for row in &selection.rows {
                    text(&row.label)?;
                    if row.values.len() > MAX_TEMPLATE_SELECTION_MODELS {
                        return Err(TemplateLimitError::TooLarge("template_too_many_columns"));
                    }
                    for value in &row.values {
                        text(value)?;
                    }
                }
                for item in &selection.provenance {
                    text(item)?;
                }
                Ok(())
            }
            ClipTemplate::Table(table) => {
                if table.columns == 0 {
                    return Err(TemplateLimitError::Invalid("bad_template_grid"));
                }
                if table.columns > MAX_TEMPLATE_TABLE_COLUMNS {
                    return Err(TemplateLimitError::TooLarge("template_too_many_columns"));
                }
                if table.rows.len() > MAX_TEMPLATE_TABLE_ROWS {
                    return Err(TemplateLimitError::TooLarge("template_too_many_rows"));
                }
                if table.header_cells.len() > MAX_TEMPLATE_HEADER_CELLS {
                    return Err(TemplateLimitError::TooLarge(
                        "template_too_many_header_cells",
                    ));
                }
                if table.footnotes.len() > MAX_TEMPLATE_FOOTNOTES {
                    return Err(TemplateLimitError::TooLarge("template_too_many_footnotes"));
                }
                if table.context_before.len() > MAX_TEMPLATE_CONTEXT_BLOCKS
                    || table.context_after.len() > MAX_TEMPLATE_CONTEXT_BLOCKS
                {
                    return Err(TemplateLimitError::TooLarge(
                        "template_too_many_context_blocks",
                    ));
                }
                text(&table.title)?;
                opt_text(&table.source_line)?;
                opt_text(&table.heading)?;
                for cell in &table.header_cells {
                    text(&cell.text)?;
                    let col = cell.col;
                    let row = cell.row;
                    let colspan = cell.colspan;
                    let rowspan = cell.rowspan;
                    if colspan == 0 || rowspan == 0 {
                        return Err(TemplateLimitError::Invalid("bad_template_grid"));
                    }
                    if col >= table.columns
                        || col.checked_add(colspan).is_none_or(|end| end > table.columns)
                        || row >= MAX_TEMPLATE_HEADER_ROWS
                        || row
                            .checked_add(rowspan)
                            .is_none_or(|end| end > MAX_TEMPLATE_HEADER_ROWS)
                    {
                        return Err(TemplateLimitError::Invalid("bad_template_grid"));
                    }
                }
                for row in &table.rows {
                    if row.cells.len() > MAX_TEMPLATE_TABLE_COLUMNS as usize {
                        return Err(TemplateLimitError::TooLarge("template_too_many_columns"));
                    }
                    for cell in &row.cells {
                        text(cell)?;
                    }
                }
                for item in table
                    .footnotes
                    .iter()
                    .chain(table.context_before.iter())
                    .chain(table.context_after.iter())
                {
                    text(item)?;
                }
                Ok(())
            }
        }
    }

    /// 模板标题（用于搜索或调试摘要）。
    pub fn title(&self) -> &str {
        match self {
            ClipTemplate::Product(template) => &template.title,
            ClipTemplate::Selection(template) => &template.title,
            ClipTemplate::Table(template) => &template.title,
        }
    }

    /// 把模板内的图片地址按核心下载映射改写成本地相对路径。
    ///
    /// - 命中映射（含规范 URL / `files/` 前缀等既有口径）：替换为本地相对路径；
    /// - 全透明占位图被核心丢弃（`dropped` 含该地址）：从商品图集移除，不留下空框；
    /// - 下载失败没有映射：保留原远程地址，由桌面端显示缺图占位。
    #[cfg(not(target_family = "wasm"))]
    pub fn rewrite_images(
        &mut self,
        mapping: &HashMap<String, String>,
        dropped: &HashSet<String>,
    ) {
        let ClipTemplate::Product(template) = self else {
            return;
        };
        let mut images = Vec::with_capacity(template.images.len());
        for mut image in template.images.drain(..) {
            let raw = image.url.trim().to_string();
            if raw.is_empty() {
                continue;
            }
            if let Some(local) = crate::article::lookup_local_image(&raw, mapping) {
                image.url = local;
                images.push(image);
                continue;
            }
            if was_dropped_image(&raw, dropped) {
                continue;
            }
            image.url = raw;
            images.push(image);
        }
        template.images = images;
    }
}

#[cfg(not(target_family = "wasm"))]
fn was_dropped_image(url: &str, dropped: &HashSet<String>) -> bool {
    if dropped.contains(url) {
        return true;
    }
    let normalized = crate::article::normalize_url(Some(url));
    if !normalized.is_empty() && dropped.contains(&normalized) {
        return true;
    }
    let stripped = url.replace('\\', "/");
    dropped.contains(&stripped)
        || stripped
            .strip_prefix("files/")
            .is_some_and(|relative| dropped.contains(relative))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serde_tag_and_old_payload_shapes_stay_compatible() {
        let product: ClipTemplate = serde_json::from_value(serde_json::json!({
            "kind": "product",
            "title": "台灯",
            "price": "¥ 369",
            "price_conditions": ["会员券后 ¥329"],
            "images": [{"url": "https://cdn.example.com/a.jpg", "alt": "正面"}],
            "selected_variant": [{"label": "已选款式", "value": "插电款"}],
            "attributes": [{"label": "材质", "value": "铝"}]
        }))
        .unwrap();
        assert!(matches!(product, ClipTemplate::Product(_)));
        let value = serde_json::to_value(&product).unwrap();
        assert_eq!(value["kind"], "product");
        assert!(value["price_conditions"].is_array());

        let table: ClipTemplate = serde_json::from_value(serde_json::json!({
            "kind": "table",
            "title": "温升报告",
            "columns": 2,
            "header_cells": [{"text": "组", "row": 0, "col": 0, "colspan": 1, "rowspan": 1}],
            "rows": [{"cells": ["A", "—"], "checked": true}],
            "row_selectable": true
        }))
        .unwrap();
        assert!(matches!(table, ClipTemplate::Table(_)));

        let selection: ClipTemplate = serde_json::from_value(serde_json::json!({
            "kind": "selection",
            "title": "参数对比",
            "models": [{"name": "R63"}],
            "rows": [{"label": "质量 (kg)", "values": ["28"]}],
            "provenance": ["样本第 24 页"]
        }))
        .unwrap();
        assert_eq!(selection.title(), "参数对比");
        // 未知标签直接拒绝，不静默当普通正文吞掉错误结构。
        assert!(serde_json::from_value::<ClipTemplate>(serde_json::json!({"kind": "unknown"})).is_err());
    }

    #[test]
    fn rewrite_images_replaces_local_drops_transparent_and_keeps_failed_remote() {
        let mut template = ClipTemplate::Product(ProductTemplate {
            title: "台灯".into(),
            price: Some("¥ 369".into()),
            images: vec![
                TemplateImage {
                    url: "https://cdn.example.com/a.jpg#frag".into(),
                    alt: Some("正面".into()),
                },
                TemplateImage {
                    url: "https://cdn.example.com/transparent.png".into(),
                    alt: None,
                },
                TemplateImage {
                    url: "https://cdn.example.com/missing.jpg".into(),
                    alt: Some("缺失".into()),
                },
            ],
            ..Default::default()
        });
        let mut mapping = HashMap::new();
        mapping.insert(
            "https://cdn.example.com/a.jpg".into(),
            "files/inline/a.jpg".into(),
        );
        let mut dropped = HashSet::new();
        dropped.insert("https://cdn.example.com/transparent.png".into());
        template.rewrite_images(&mapping, &dropped);
        let ClipTemplate::Product(product) = template else {
            panic!("expected product");
        };
        assert_eq!(
            product.images,
            vec![
                TemplateImage {
                    url: "files/inline/a.jpg".into(),
                    alt: Some("正面".into()),
                },
                TemplateImage {
                    url: "https://cdn.example.com/missing.jpg".into(),
                    alt: Some("缺失".into()),
                },
            ]
        );
        let value = serde_json::to_value(&ClipTemplate::Product(ProductTemplate::default())).unwrap();
        assert!(value.get("price").is_some_and(serde_json::Value::is_null));
    }

    #[test]
    fn validate_limits_covers_text_rows_columns_and_grid_bounds() {
        assert!(ClipTemplate::Product(ProductTemplate {
            title: "台灯".into(),
            price: None,
            ..Default::default()
        })
        .validate_limits()
        .is_ok());

        let too_long = ClipTemplate::Product(ProductTemplate {
            title: "x".repeat(MAX_TEMPLATE_TEXT_CHARS + 1),
            ..Default::default()
        });
        assert_eq!(
            too_long.validate_limits(),
            Err(TemplateLimitError::TooLarge("template_text_too_large"))
        );
        let too_many_images = ClipTemplate::Product(ProductTemplate {
            images: (0..=MAX_TEMPLATE_IMAGES)
                .map(|i| TemplateImage {
                    url: format!("https://cdn.example.com/{i}.jpg"),
                    alt: None,
                })
                .collect(),
            ..Default::default()
        });
        assert_eq!(
            too_many_images.validate_limits(),
            Err(TemplateLimitError::TooLarge("template_too_many_images"))
        );

        let selection_rows = (0..=MAX_TEMPLATE_SELECTION_ROWS)
            .map(|i| SelectionRow {
                label: format!("参数 {i}"),
                values: vec!["1".into()],
            })
            .collect();
        assert_eq!(
            ClipTemplate::Selection(SelectionTemplate {
                title: "参数对比".into(),
                rows: selection_rows,
                ..Default::default()
            })
            .validate_limits(),
            Err(TemplateLimitError::TooLarge("template_too_many_rows"))
        );

        let valid_table = ClipTemplate::Table(TableTemplate {
            title: "表格".into(),
            columns: 2,
            header_cells: vec![TableHeaderCell {
                text: "列".into(),
                row: 0,
                col: 0,
                colspan: 2,
                rowspan: 1,
            }],
            rows: vec![TableRow {
                cells: vec!["a".into(), "b".into()],
                checked: false,
            }],
            ..Default::default()
        });
        assert!(valid_table.validate_limits().is_ok());

        let too_wide = ClipTemplate::Table(TableTemplate {
            title: "表格".into(),
            columns: MAX_TEMPLATE_TABLE_COLUMNS + 1,
            ..Default::default()
        });
        assert_eq!(
            too_wide.validate_limits(),
            Err(TemplateLimitError::TooLarge("template_too_many_columns"))
        );
        let bad_grid = ClipTemplate::Table(TableTemplate {
            title: "表格".into(),
            columns: 2,
            header_cells: vec![TableHeaderCell {
                text: "列".into(),
                row: 0,
                col: 1,
                colspan: 2,
                rowspan: 1,
            }],
            ..Default::default()
        });
        assert_eq!(
            bad_grid.validate_limits(),
            Err(TemplateLimitError::Invalid("bad_template_grid"))
        );
    }

    #[test]
    fn validate_limits_covers_source_line_alt_provenance_footnotes_and_context() {
        let long = "x".repeat(MAX_TEMPLATE_TEXT_CHARS + 1);
        for product in [
            ProductTemplate {
                source_line: Some(long.clone()),
                ..Default::default()
            },
            ProductTemplate {
                images: vec![TemplateImage {
                    url: "https://cdn.example.com/main.jpg".into(),
                    alt: Some(long.clone()),
                }],
                ..Default::default()
            },
        ] {
            assert_eq!(
                ClipTemplate::Product(product).validate_limits(),
                Err(TemplateLimitError::TooLarge("template_text_too_large"))
            );
        }

        let selection = ClipTemplate::Selection(SelectionTemplate {
            provenance: (0..=MAX_TEMPLATE_PROVENANCE).map(|i| format!("出处 {i}")).collect(),
            ..Default::default()
        });
        assert_eq!(
            selection.validate_limits(),
            Err(TemplateLimitError::TooLarge("template_too_many_provenance"))
        );

        let too_many_footnotes = ClipTemplate::Table(TableTemplate {
            title: "表格".into(),
            columns: 1,
            footnotes: (0..=MAX_TEMPLATE_FOOTNOTES).map(|i| format!("脚注 {i}")).collect(),
            ..Default::default()
        });
        assert_eq!(
            too_many_footnotes.validate_limits(),
            Err(TemplateLimitError::TooLarge("template_too_many_footnotes"))
        );
        let too_many_context = ClipTemplate::Table(TableTemplate {
            title: "表格".into(),
            columns: 1,
            context_before: (0..=MAX_TEMPLATE_CONTEXT_BLOCKS)
                .map(|i| format!("前文 {i}"))
                .collect(),
            ..Default::default()
        });
        assert_eq!(
            too_many_context.validate_limits(),
            Err(TemplateLimitError::TooLarge(
                "template_too_many_context_blocks"
            ))
        );
    }
}
