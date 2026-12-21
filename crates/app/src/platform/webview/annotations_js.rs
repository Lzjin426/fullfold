//! 网页快照标注双向同步：注入脚本、上下文 8 色/样式渲染与 IPC 解析。
//!
//! 快照页的原生子窗口恒压在 GPUI 之上，因此浮条必须用 Closed Shadow DOM
//! 在 WebView 内部渲染；所有样式以内联 `!important` 落到 `<ff-hl>` 上，既
//! 不受宿主站点 CSS 污染，也不强制 `surroundContents` 破坏跨元素 DOM。

use fullfold_core::highlight::{HighlightStyle, HIGHLIGHT_COLORS};

use crate::api::Highlight;

use super::annotations_js_script::ANNOTATIONS_JS;

/// 注入到快照页的标注脚本（主脚本 + 随文边注层脚本）。
pub fn annotations_js() -> String {
    format!("{ANNOTATIONS_JS}\n{}", super::annotations_margin_js::ANNOTATIONS_MARGIN_JS)
}

fn hex(v: u32) -> String {
    format!("#{v:06X}")
}

/// 生成 `window.__ffAnno.sync` 的全量幂等载荷。
pub fn annotations_sync_payload(highlights: &[Highlight], is_dark: bool) -> String {
    annotations_sync_payload_for_lang(highlights, is_dark, crate::i18n::lang())
}

/// 带视图状态的载荷：宽窗快照随文边注层由 `notes_open` 驱动开合。
pub fn annotations_sync_payload_for_view(
    highlights: &[Highlight],
    is_dark: bool,
    notes_open: bool,
) -> String {
    payload_with_lang(highlights, is_dark, crate::i18n::lang(), notes_open, "")
}

/// 带当前文章身份的载荷：快照页转发 Cmd+Z / Cmd+Shift+Z 时回传文章 ID 供宿主校验。
pub fn annotations_sync_payload_for_item(
    highlights: &[Highlight],
    is_dark: bool,
    notes_open: bool,
    item_id: &str,
) -> String {
    payload_with_lang(highlights, is_dark, crate::i18n::lang(), notes_open, item_id)
}

/// 以显式语言生成载荷；测试可绕开全局语言状态做确定性断言。
pub(crate) fn annotations_sync_payload_for_lang(
    highlights: &[Highlight],
    is_dark: bool,
    lang: crate::i18n::Lang,
) -> String {
    payload_with_lang(highlights, is_dark, lang, false, "")
}

fn payload_with_lang(
    highlights: &[Highlight],
    is_dark: bool,
    lang: crate::i18n::Lang,
    notes_open: bool,
    item_id: &str,
) -> String {
    let english = lang == crate::i18n::Lang::En;
    let tr = |zh: &'static str| crate::i18n::translate_for(lang, zh);
    let palette: Vec<serde_json::Value> = HIGHLIGHT_COLORS
        .iter()
        .map(|c| {
            serde_json::json!({
                "key": c.key,
                "label": if english { c.label_en } else { c.label_zh },
                "dot": hex(c.dot),
                "lightBg": hex(c.light_bg),
                "lightBgAlpha": c.light_bg_alpha,
                "darkBg": hex(c.dark_bg),
                "darkBgAlpha": c.dark_bg_alpha,
                "lightLine": hex(c.light_line),
                "darkLine": hex(c.dark_line),
                "lightHaloAlpha": c.light_halo_alpha,
                "darkHaloAlpha": c.dark_halo_alpha,
            })
        })
        .collect();
    let items: Vec<serde_json::Value> = highlights
        .iter()
        .map(|hl| {
            serde_json::json!({
                "id": hl.id,
                "start": hl.start,
                "end": hl.end,
                "quote": hl.quote,
                "prefix": hl.prefix,
                "suffix": hl.suffix,
                "color": fullfold_core::highlight::normalize_color_key(&hl.color),
                "style": hl.style.as_str(),
                "note": hl.note,
                "rel_pos": hl.start,
            })
        })
        .collect();
    serde_json::json!({
        "dark": is_dark,
        "notes_open": notes_open,
        "item_id": item_id,
        "highlights": items,
        "palette": palette,
        "ui": {
            "add_note": tr("写批注"),
            "edit_note": tr("改批注"),
            "copy": tr("复制"),
            "delete": tr("删除"),
            "save": tr("保存"),
            "cancel": tr("取消"),
            "note_placeholder": tr("写下你的批注…"),
            "style_highlight": tr("高亮"),
            "style_underline": tr("下划线"),
            "notes_title": tr("划词标注"),
            "snapshot_only": tr("仅网页快照标注"),
            "snapshot_only_badge": tr("仅网页快照"),
            "copy_all": tr("复制全部"),
            "collapse": tr("收起"),
            "locate": tr("定位"),
        },
    })
    .to_string()
}

/// 快照页 → 宿主的标注 IPC 消息。
#[derive(Clone, Debug, PartialEq)]
pub enum SnapshotAnnotationMessage {
    /// 页面 DOM 已就绪，宿主可下发首份标注载荷。
    Ready,
    /// 在快照页新建标注（按引文上下文反查纯净正文偏移，找不到则保留 0..0）。
    Create {
        quote: String,
        prefix: String,
        suffix: String,
        rel_pos: usize,
        color: String,
        style: HighlightStyle,
        note: String,
    },
    /// 修改样式 / 颜色 / 批注文字。
    Update {
        id: String,
        color: Option<String>,
        style: Option<HighlightStyle>,
        note: Option<String>,
    },
    /// 删除标注。
    Delete { id: String },
    /// 快照页内 Cmd/Ctrl+Z：携带当前文章身份，由宿主在当前文章标注历史里撤销一步。
    Undo { item_id: String },
    /// 快照页内 Cmd/Ctrl+Shift+Z（或 Cmd/Ctrl+Y）：重做一步。
    Redo { item_id: String },
    /// 点击/聚焦已有标注。
    Focus { id: String },
    /// 窄窗点击行侧折叠标记：展开标注层（与顶栏入口同一状态）。
    Open,
    /// 收起标注层（快照页内轻量头部 / 窄窗卡片层关闭）。
    Close,
}

fn text_field(obj: &serde_json::Value, key: &str, max_chars: usize) -> String {
    obj.get(key)
        .and_then(|v| v.as_str())
        .map(|s| s.chars().take(max_chars).collect::<String>())
        .unwrap_or_default()
}

/// 解析快照页发来的 IPC；非标注消息返回 `None`。
pub fn parse_annotation_message(raw: &str) -> Option<SnapshotAnnotationMessage> {
    let value: serde_json::Value = serde_json::from_str(raw).ok()?;
    let kind = value.get("type")?.as_str()?;
    match kind {
        "snapshot-ready" => Some(SnapshotAnnotationMessage::Ready),
        "hl-create" => {
            let quote = text_field(&value, "quote", 4000);
            if quote.trim().is_empty() {
                return None;
            }
            Some(SnapshotAnnotationMessage::Create {
                quote,
                prefix: text_field(&value, "prefix", 64),
                suffix: text_field(&value, "suffix", 64),
                rel_pos: value.get("rel_pos").and_then(|v| v.as_u64()).unwrap_or(0) as usize,
                color: fullfold_core::highlight::normalize_color_key(&text_field(
                    &value, "color", 24,
                ))
                .to_string(),
                style: HighlightStyle::from_wire(value.get("style").and_then(|v| v.as_str())),
                note: text_field(&value, "note", 4000),
            })
        }
        "hl-update" => {
            let id = text_field(&value, "id", 96);
            if id.trim().is_empty() {
                return None;
            }
            let color = value
                .get("color")
                .and_then(|v| v.as_str())
                .map(|c| fullfold_core::highlight::normalize_color_key(c).to_string());
            let style = value
                .get("style")
                .and_then(|v| v.as_str())
                .map(|s| HighlightStyle::from_wire(Some(s)));
            let note = value
                .get("note")
                .and_then(|v| v.as_str())
                .map(|s| s.chars().take(4000).collect::<String>());
            if color.is_none() && style.is_none() && note.is_none() {
                return None;
            }
            Some(SnapshotAnnotationMessage::Update {
                id,
                color,
                style,
                note,
            })
        }
        "hl-delete" => {
            let id = text_field(&value, "id", 96);
            (!id.trim().is_empty()).then_some(SnapshotAnnotationMessage::Delete { id })
        }
        "hl-undo" | "hl-redo" => {
            let item_id = text_field(&value, "item_id", 96);
            if item_id.trim().is_empty() {
                return None;
            }
            Some(if kind == "hl-undo" {
                SnapshotAnnotationMessage::Undo { item_id }
            } else {
                SnapshotAnnotationMessage::Redo { item_id }
            })
        }
        "hl-focus" => {
            let id = text_field(&value, "id", 96);
            (!id.trim().is_empty()).then_some(SnapshotAnnotationMessage::Focus { id })
        }
        "anno-open" => Some(SnapshotAnnotationMessage::Open),
        "anno-close" => Some(SnapshotAnnotationMessage::Close),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::Highlight;

    #[::core::prelude::v1::test]
    fn injected_script_defines_sync_reveal_and_snapshot_ready_handshake() {
        let js = annotations_js();
        assert!(js.contains("window.__ffAnno"));
        assert!(js.contains("snapshot-ready"));
        assert!(js.contains("hl-create"));
        assert!(js.contains("hl-update"));
        assert!(js.contains("hl-delete"));
        assert!(js.contains("attachShadow({ mode: 'closed' })"));
        assert!(js.contains("ff-hl"));
    }

    #[::core::prelude::v1::test]
    fn payload_contains_8_color_palette_styles_and_context() {
        let hl = Highlight {
            id: "hl_1".into(),
            start: 3,
            end: 9,
            quote: "引文".into(),
            color: "purple".into(),
            style: HighlightStyle::Wavy,
            note: "批注".into(),
            created_at: 1,
            prefix: "前".into(),
            suffix: "后".into(),
        };
        let payload = annotations_sync_payload(&[hl], true);
        let value: serde_json::Value = serde_json::from_str(&payload).unwrap();
        assert_eq!(value["dark"], true);
        assert_eq!(value["palette"].as_array().unwrap().len(), 8);
        assert_eq!(value["highlights"][0]["style"], "wavy");
        assert_eq!(value["highlights"][0]["color"], "purple");
        assert_eq!(value["highlights"][0]["prefix"], "前");
    }

    #[::core::prelude::v1::test]
    fn parses_annotation_ipc_messages_and_rejects_garbage() {
        assert_eq!(
            parse_annotation_message(r#"{"type":"snapshot-ready"}"#),
            Some(SnapshotAnnotationMessage::Ready)
        );
        let create = parse_annotation_message(
            r#"{"type":"hl-create","quote":"同词","prefix":"前","suffix":"后","rel_pos":8,"color":"coral","style":"underline","note":"备注"}"#,
        )
        .unwrap();
        assert_eq!(
            create,
            SnapshotAnnotationMessage::Create {
                quote: "同词".into(),
                prefix: "前".into(),
                suffix: "后".into(),
                rel_pos: 8,
                color: "red".into(),
                style: HighlightStyle::Underline,
                note: "备注".into(),
            }
        );
        let update = parse_annotation_message(
            r#"{"type":"hl-update","id":"hl_1","style":"wavy","note":"新"}"#,
        )
        .unwrap();
        assert_eq!(
            update,
            SnapshotAnnotationMessage::Update {
                id: "hl_1".into(),
                color: None,
                style: Some(HighlightStyle::Wavy),
                note: Some("新".into()),
            }
        );
        assert_eq!(
            parse_annotation_message(r#"{"type":"hl-delete","id":"hl_1"}"#),
            Some(SnapshotAnnotationMessage::Delete {
                id: "hl_1".into()
            })
        );
        assert_eq!(
            parse_annotation_message(r#"{"type":"hl-focus","id":"hl_1"}"#),
            Some(SnapshotAnnotationMessage::Focus {
                id: "hl_1".into()
            })
        );
        assert_eq!(parse_annotation_message("not json"), None);
        assert_eq!(parse_annotation_message(r#"{"type":"hl-create","quote":"  "}"#), None);
        assert_eq!(parse_annotation_message(r#"{"type":"hl-update","id":""}"#), None);
        assert_eq!(parse_annotation_message(r#"{"type":"other"}"#), None);
        assert_eq!(
            parse_annotation_message(r#"{"type":"anno-open"}"#),
            Some(SnapshotAnnotationMessage::Open)
        );
        assert_eq!(
            parse_annotation_message(r#"{"type":"anno-close"}"#),
            Some(SnapshotAnnotationMessage::Close)
        );
        let pay = annotations_sync_payload_for_view(&[], false, true);
        let val: serde_json::Value = serde_json::from_str(&pay).unwrap();
        assert_eq!(val["notes_open"], true);
    }
}
