//! 模板字段在核心捕获、item.json 持久化与强制重抓中的往返测试（无需网络）。

use std::fs;

use fullfold_core::{
    Backend, CaptureArticle, CaptureImage, CaptureKind, CapturePayload, CaptureSource,
    ClipTemplate, Fullfold, ProductTemplate, SelectionModel, SelectionRow, SelectionTemplate,
    TableHeaderCell, TableRow, TableTemplate, TemplateImage,
};

fn source() -> CaptureSource {
    CaptureSource {
        url: "https://shop.example.com/product/lamp".into(),
        title: "暮色 M2 蘑菇台灯".into(),
        site: "shop.example.com".into(),
        ..Default::default()
    }
}

fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((bytes.len() + 2) / 3 * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 { TABLE[((n >> 6) & 63) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { TABLE[(n & 63) as usize] as char } else { '=' });
    }
    out
}

fn png_data_url() -> String {
    let image = image::RgbaImage::from_pixel(8, 8, image::Rgba([220, 40, 60, 255]));
    let mut bytes = Vec::new();
    image
        .write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png)
        .unwrap();
    format!(
        "data:image/png;base64,{}",
        base64_encode(&bytes)
    )
}

fn inline_image(url: &str, role: &str) -> CaptureImage {
    CaptureImage {
        url: url.to_string(),
        role: role.to_string(),
        data_base64: Some(png_data_url()),
        ..Default::default()
    }
}

fn product_template(price: &str) -> ClipTemplate {
    ClipTemplate::Product(ProductTemplate {
        title: "暮色 M2 蘑菇台灯".into(),
        source_line: Some("木屿家居旗舰店".into()),
        subtitle: Some("雾松绿 · 经典款 · 直径 28 cm".into()),
        price: Some(price.into()),
        currency: Some("CNY".into()),
        price_conditions: vec!["会员券后 ¥329，保留原标价。".into()],
        images: vec![
            TemplateImage {
                url: "https://shop.example.com/img/lamp.jpg".into(),
                alt: Some("蘑菇台灯".into()),
            },
            TemplateImage {
                url: "https://shop.example.com/img/missing.jpg".into(),
                alt: None,
            },
        ],
        selected_variant: vec![fullfold_core::TemplateField {
            label: "已选款式".into(),
            value: "插电款".into(),
        }],
        attributes: vec![],
    })
}

fn article_payload(template: Option<ClipTemplate>, markdown: &str, refresh: bool) -> CapturePayload {
    CapturePayload {
        kind: CaptureKind::Article,
        source: source(),
        images: vec![inline_image(
            "https://shop.example.com/img/lamp.jpg",
            "inline",
        )],
        article: Some(CaptureArticle {
            markdown: markdown.into(),
            html: "<html><body><h1>暮色 M2 蘑菇台灯</h1><p>商品正文。</p></body></html>".into(),
            text: "商品正文".into(),
            reading_min: 1,
            template,
            chat: None,
            ..CaptureArticle::default()
        }),
        refresh,
        ..Default::default()
    }
}

#[test]
fn product_template_persists_rewrites_local_images_and_survives_reopen() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();
    let report = backend
        .save_capture(
            &article_payload(
                Some(product_template("¥ 369")),
                "# 暮色 M2 蘑菇台灯\n\n商品正文。\n",
                false,
            ),
            &mut |_| {},
        )
        .unwrap();
    let id = report.items[0].clone();
    let item = backend.item(&id).unwrap();
    let template = item.template.as_ref().expect("模板应写入条目");
    let ClipTemplate::Product(product) = template else {
        panic!("应为商品模板");
    };
    assert_eq!(product.price.as_deref(), Some("¥ 369"));
    assert_eq!(
        product.selected_variant[0].label, "已选款式",
        "选中款式原样保存"
    );
    assert_eq!(product.price_conditions[0], "会员券后 ¥329，保留原标价。");
    assert!(
        product.images[0].url.starts_with("files/"),
        "下载成功的模板图应改写到本地 files/ 路径：{:?}",
        product.images[0]
    );
    assert!(library.exists());
    assert!(
        product.images.iter().any(|image| image.url
            == "https://shop.example.com/img/missing.jpg"),
        "没有下载映射的模板图保留原地址，不伪造本地路径"
    );
    assert_eq!(product.images[0].alt.as_deref(), Some("蘑菇台灯"));

    // item.json 是唯一真相源：模板字段直接落在其中，关闭重开仍可读。
    let mut item_json_path = None;
    for year in fs::read_dir(&library).unwrap().flatten() {
        let Ok(months) = fs::read_dir(year.path()) else { continue };
        for month in months.flatten() {
            let Ok(dirs) = fs::read_dir(month.path()) else { continue };
            for dir in dirs.flatten() {
                let path = dir.path().join("item.json");
                if !path.is_file() {
                    continue;
                }
                let value: serde_json::Value =
                    serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
                if value["id"] == serde_json::json!(id) {
                    item_json_path = Some(path);
                }
            }
        }
    }
    let json_path = item_json_path.expect("item.json");
    let raw: serde_json::Value = serde_json::from_slice(&fs::read(&json_path).unwrap()).unwrap();
    assert_eq!(raw["template"]["kind"], "product");
    assert_eq!(raw["template"]["title"], "暮色 M2 蘑菇台灯");
    drop(backend);
    let reopened = Fullfold::open(&library).unwrap();
    let reloaded = reopened.item(&id).unwrap();
    assert_eq!(
        reloaded.template.as_ref().map(ClipTemplate::title),
        Some("暮色 M2 蘑菇台灯")
    );
}

#[test]
fn refresh_replaces_template_and_old_article_without_template_has_no_field() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();
    let markdown = "# 暮色 M2 蘑菇台灯\n\n商品正文。\n";
    let first = backend
        .save_capture(&article_payload(None, markdown, false), &mut |_| {})
        .unwrap();
    let id = first.items[0].clone();
    let item = backend.item(&id).unwrap();
    assert!(item.template.is_none(), "旧/无证据载荷不得凭空生成模板");

    // 同正文强制重抓：模板字段按新载荷更新（选择型模板替换旧值）。
    let refresh_template = ClipTemplate::Selection(SelectionTemplate {
        title: "选型对比".into(),
        models: vec![SelectionModel {
            name: "R63".into(),
            note: None,
        }],
        rows: vec![SelectionRow {
            label: "质量 (kg)".into(),
            values: vec!["28".into()],
        }],
        provenance: vec!["样本 P.24".into()],
        ..Default::default()
    });
    let refreshed = backend
        .save_capture(
            &article_payload(Some(refresh_template), markdown, true),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(refreshed.duplicates, 1);
    let item = backend.item(&id).unwrap();
    match item.template.as_ref().expect("刷新后模板应更新") {
        ClipTemplate::Selection(selection) => {
            assert_eq!(selection.models[0].name, "R63");
            assert_eq!(selection.rows[0].values, vec!["28".to_string()]);
        }
        other => panic!("刷新后应为选型模板：{other:?}"),
    }

    // 表格模板同样经 item.json 往返（无需图片）。
    let tmp2 = tempfile::tempdir().unwrap();
    let library2 = tmp2.path().join("library");
    let backend2 = Fullfold::open(&library2).unwrap();
    let table = ClipTemplate::Table(TableTemplate {
        title: "不同负载下的稳态温度".into(),
        heading: Some("表 3 轴承测点温度".into()),
        columns: 2,
        header_cells: vec![TableHeaderCell {
            text: "试验组".into(),
            row: 2,
            col: 0,
            colspan: 1,
            rowspan: 2,
        }],
        rows: vec![TableRow {
            cells: vec!["A 组".into(), "—".into()],
            checked: true,
        }],
        row_selectable: true,
        footnotes: vec!["原表以「—」表示，不按零值处理。".into()],
        ..Default::default()
    });
    let mut payload = article_payload(Some(table), "# 温升报告\n\n正文。\n", false);
    payload.images.clear();
    let saved = backend2.save_capture(&payload, &mut |_| {}).unwrap();
    let item = backend2.item(&saved.items[0]).unwrap();
    let ClipTemplate::Table(table) = item.template.expect("表格模板") else {
        panic!("应为表格模板");
    };
    assert_eq!(table.header_cells[0].colspan, 1);
    assert_eq!(table.header_cells[0].rowspan, 2);
    assert!(table.rows[0].checked);
    assert_eq!(table.rows[0].cells[1], "—");
}

#[test]
fn oversized_template_is_rejected_and_missing_price_persists_as_null() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(tmp.path().join("library")).unwrap();
    let bad_table = ClipTemplate::Table(TableTemplate {
        title: "超宽表格".into(),
        columns: fullfold_core::MAX_TEMPLATE_TABLE_COLUMNS + 1,
        ..Default::default()
    });
    let error = backend
        .save_capture(
            &article_payload(Some(bad_table), "# 超宽表格\n\n正文。\n", false),
            &mut |_| {},
        )
        .unwrap_err();
    assert!(
        error.to_string().contains("template_too_many_columns"),
        "超限模板应在下载/写盘前被核心拒绝：{error}"
    );

    let tmp2 = tempfile::tempdir().unwrap();
    let library = tmp2.path().join("library");
    let backend = Fullfold::open(&library).unwrap();
    let mut product = product_template("¥ 369");
    if let ClipTemplate::Product(template) = &mut product {
        template.price = None;
        template.currency = None;
    }
    let report = backend
        .save_capture(
            &article_payload(Some(product), "# 无价商品\n\n商品正文。\n", false),
            &mut |_| {},
        )
        .unwrap();
    let item = backend.item(&report.items[0]).unwrap();
    let template = item.template.expect("模板应保留");
    let ClipTemplate::Product(product) = template else {
        panic!("应为商品模板");
    };
    assert!(product.price.is_none());
    let mut item_json = None;
    for year in fs::read_dir(&library).unwrap().flatten() {
        let Ok(months) = fs::read_dir(year.path()) else { continue };
        for month in months.flatten() {
            let Ok(dirs) = fs::read_dir(month.path()) else { continue };
            for dir in dirs.flatten() {
                let path = dir.path().join("item.json");
                if path.is_file() {
                    item_json = Some(path);
                }
            }
        }
    }
    let raw: serde_json::Value =
        serde_json::from_slice(&fs::read(item_json.expect("item.json")).unwrap()).unwrap();
    assert!(raw["template"].get("price").is_some_and(serde_json::Value::is_null));
}
