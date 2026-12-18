use super::*;
use fullfold_core::{
    ClipTemplate, SelectionModel, SelectionRow, SelectionTemplate, TableHeaderCell, TableRow,
    TableTemplate,
};

fn table_template(rows: Vec<TableRow>) -> TableTemplate {
    TableTemplate {
        title: "不同负载下的稳态温度".into(),
        heading: Some("表 3 轴承测点温度".into()),
        columns: 6,
        header_cells: vec![
            TableHeaderCell {
                text: "试验组".into(),
                row: 0,
                col: 0,
                colspan: 1,
                rowspan: 2,
            },
            TableHeaderCell {
                text: "负载率".into(),
                row: 0,
                col: 1,
                colspan: 1,
                rowspan: 2,
            },
            TableHeaderCell {
                text: "测点温度 (°C)".into(),
                row: 0,
                col: 2,
                colspan: 2,
                rowspan: 1,
            },
            TableHeaderCell {
                text: "输入侧".into(),
                row: 1,
                col: 2,
                colspan: 1,
                rowspan: 1,
            },
            TableHeaderCell {
                text: "输出侧".into(),
                row: 1,
                col: 3,
                colspan: 1,
                rowspan: 1,
            },
        ],
        rows,
        row_selectable: true,
        footnotes: vec!["原表以「—」表示，不按零值处理。".into()],
        ..Default::default()
    }
}

fn checked_rows() -> Vec<TableRow> {
    vec![
        TableRow {
            cells: vec!["A 组".into(), "100%".into(), "68.2".into(), "71.5".into()],
            checked: true,
        },
        TableRow {
            cells: vec!["B 组".into(), "100%".into(), "72.4".into(), "— *".into()],
            checked: true,
        },
        TableRow {
            cells: vec!["A 组".into(), "50%".into(), "51.3".into(), "54.0".into()],
            checked: false,
        },
        TableRow {
            cells: vec!["B 组".into(), "50%".into(), "53.1".into(), "55.8".into()],
            checked: false,
        },
    ]
}

#[::core::prelude::v1::test]
fn template_state_initializes_checked_rows_from_source_table() {
    let template = ClipTemplate::Table(table_template(checked_rows()));
    let state = TemplateViewState::for_template(Some(&template));
    assert_eq!(state.checked_rows, vec![true, true, false, false]);
    assert!(!state.diff_only);
    assert!(!state.only_checked);
    assert_eq!(state.image_index, 0);

    // 非表格模板或普通文章没有行勾选态。
    assert!(TemplateViewState::for_template(None).checked_rows.is_empty());
    let selection = ClipTemplate::Selection(SelectionTemplate {
        title: "参数对比".into(),
        models: vec![SelectionModel {
            name: "R63".into(),
            note: None,
        }],
        rows: vec![SelectionRow {
            label: "质量 (kg)".into(),
            values: vec!["28".into()],
        }],
        ..Default::default()
    });
    assert!(TemplateViewState::for_template(Some(&selection)).checked_rows.is_empty());
}

#[::core::prelude::v1::test]
fn table_only_checked_filters_rows_and_reports_empty_selection() {
    let template = table_template(checked_rows());
    let mut state = TemplateViewState::for_template(Some(&ClipTemplate::Table(template.clone())));
    assert_eq!(visible_table_rows(&template, &state), vec![0, 1, 2, 3]);
    assert!(!table_selection_empty(&template, &state));

    state.only_checked = true;
    assert_eq!(visible_table_rows(&template, &state), vec![0, 1]);
    assert!(!table_selection_empty(&template, &state));

    // 勾掉两行后筛选视图为空，提示文案应显示。
    let defaults: Vec<bool> = template.rows.iter().map(|row| row.checked).collect();
    toggle_table_row(&mut state, &defaults, 0);
    toggle_table_row(&mut state, &defaults, 1);
    assert!(visible_table_rows(&template, &state).is_empty());
    assert!(table_selection_empty(&template, &state));

    // 关闭筛选后仍能看到所有行（未勾选行可单独查看），并可重新勾选。
    state.only_checked = false;
    assert_eq!(visible_table_rows(&template, &state), vec![0, 1, 2, 3]);
    toggle_table_row(&mut state, &defaults, 2);
    assert_eq!(state.checked_rows, vec![false, false, true, false]);
    assert!(table_row_checked(&template, &state, 2));

    // 不可勾选的表即使 filter 残留也不隐藏行。
    let mut plain = template.clone();
    plain.row_selectable = false;
    let mut plain_state = TemplateViewState::default();
    plain_state.only_checked = true;
    assert_eq!(visible_table_rows(&plain, &plain_state), vec![0, 1, 2, 3]);
    assert!(!table_selection_empty(&plain, &plain_state));
}

#[::core::prelude::v1::test]
fn table_grid_helpers_keep_multilevel_spans_and_clamp_columns() {
    let template = table_template(checked_rows());
    assert_eq!(table_columns(&template), 6);
    let cells = normalized_header_cells(&template, 6);
    assert_eq!(header_grid_height(&cells), 2);
    // 首个跨两行表头与跨两列分组都保留原坐标。
    assert_eq!((cells[0].col, cells[0].rowspan), (0, 2));
    assert_eq!((cells[2].col, cells[2].colspan), (2, 2));

    // 宽行决定列数；异常跨列被夹紧到实际列数内，不会生成越界网格。
    let mut wide = template.clone();
    wide.rows = vec![TableRow {
        cells: vec!["A".into(); 7],
        checked: false,
    }];
    wide.columns = 2;
    assert_eq!(table_columns(&wide), 7);
    let clamped = normalized_header_cells(&wide, 4);
    for cell in clamped {
        assert!(cell.col as usize + cell.colspan as usize <= 4);
        assert!(cell.colspan >= 1 && cell.rowspan >= 1);
    }
}

#[::core::prelude::v1::test]
fn selection_diff_view_hides_only_identical_rows_and_preserves_missing_values() {
    let rows = vec![
        SelectionRow {
            label: "速比 i".into(),
            values: vec!["25".into(), "25".into(), "25".into()],
        },
        SelectionRow {
            label: "额定输出扭矩 (N·m)".into(),
            values: vec!["315".into(), "560".into(), "900".into()],
        },
        SelectionRow {
            label: "质量 (kg)".into(),
            values: vec!["28".into(), "46".into(), "".into()],
        },
        SelectionRow {
            label: "带空格相同".into(),
            values: vec![" 60 r/min ".into(), "60   r/min".into(), "60\tr/min".into()],
        },
        SelectionRow {
            label: "两列空白".into(),
            values: vec!["".into(), "  ".into(), "".into()],
        },
    ];
    assert_eq!(visible_selection_rows(&rows, 3, false), vec![0, 1, 2, 3, 4]);
    // 只看差异：全空行与全列归一后相等的行隐藏；一边有值一边缺失保留。
    assert_eq!(visible_selection_rows(&rows, 3, true), vec![1, 2]);
    // 原始行值/单位不被 UI 归一改动。
    assert_eq!(rows[3].values[0], " 60 r/min ");
    assert_eq!(rows[2].values[2], "");

    let edge = vec![
        SelectionRow {
            label: "一边缺失".into(),
            values: vec!["".into(), "有值".into(), "".into()],
        },
        SelectionRow {
            label: "少一列".into(),
            values: vec!["25".into()],
        },
        SelectionRow {
            label: "全空".into(),
            values: vec!["".into(), "  ".into(), "".into()],
        },
        SelectionRow {
            label: "全部相同".into(),
            values: vec!["25".into(), "25	".into(), " 25 ".into()],
        },
    ];
    // 模型列数 2：少一列的行按缺失空串补齐，与有值不同 → 保留；全空与全相同隐藏。
    assert_eq!(visible_selection_rows(&edge, 2, true), vec![0, 1]);
    assert_eq!(visible_selection_rows(&edge, 3, true), vec![0, 1]);
}

#[::core::prelude::v1::test]
fn template_page_slice_clamps_large_tables_and_empty_filters() {
    assert_eq!(page_slice(0, 5, 50), (0, 0, 0, 1));
    assert_eq!(page_slice(120, 0, 50), (0, 50, 0, 3));
    assert_eq!(page_slice(120, 2, 50), (100, 120, 2, 3));
    // 筛选后页数变少时夹到最后一页，不出现空页。
    assert_eq!(page_slice(60, 99, 50), (50, 60, 1, 2));
    // 大表分页常量保持有界单页单元格规模。
    assert!(TABLE_ROWS_PER_PAGE <= 60);
    assert!(SELECTION_MODELS_PER_PAGE <= 24);
    assert!(SELECTION_ROWS_PER_PAGE <= 80);
}

#[::core::prelude::v1::test]
fn template_image_urls_cap_extra_hydration_targets() {
    let images = (0..(fullfold_core::MAX_TEMPLATE_IMAGES + 5))
        .map(|i| fullfold_core::TemplateImage {
            url: format!("files/inline/{i}.gif"),
            alt: None,
        })
        .collect();
    let template = ClipTemplate::Product(fullfold_core::ProductTemplate {
        title: "台灯".into(),
        price: None,
        images,
        ..Default::default()
    });
    let urls = template_image_urls(Some(&template));
    assert_eq!(urls.len(), fullfold_core::MAX_TEMPLATE_IMAGES);
    assert!(urls.iter().all(|url| url.starts_with("files/inline/")));
}

#[::core::prelude::v1::test]
fn template_i18n_keys_cover_displayed_labels() {
    for key in [
        "剪藏时页面价",
        "查看原页优惠和价格条件",
        "图片未保存到本地",
        "只看差异",
        "{n} 款候选型号",
        "参数",
        "原页未列",
        "我的备注",
        "查看参数出处与适用条件",
        "仅看已选行",
        "尚未选择行，请关闭筛选后勾选。",
        "展开表格前后的原文",
        "原页未提供价格",
        "上一页",
        "下一页",
        "第 {page} / {total} 页",
    ] {
        assert!(crate::i18n::has_key(key), "缺少桌面文案：{key}");
    }
}
