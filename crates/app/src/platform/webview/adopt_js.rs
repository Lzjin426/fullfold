//! 网页快照正文配图「加入图库 / 已加入图库」桥接：脚本、载荷与 IPC 解析。

use std::collections::HashMap;

use crate::api::ArticleImageState;

use super::adopt_js_script::ADOPT_IMAGE_JS_TEMPLATE;
use super::protocol::LOCAL_SRC_PREFIXES;

/// 注入到快照页的配图入库脚本（只认本条目本地协议真实配图白名单）。
pub fn adopt_image_js() -> String {
    let prefixes = LOCAL_SRC_PREFIXES
        .iter()
        .map(|prefix| format!("'{prefix}'"))
        .collect::<Vec<_>>()
        .join(", ");
    ADOPT_IMAGE_JS_TEMPLATE.replace("__LOCAL_PREFIXES__", &prefixes)
}

/// 快照页 → 宿主的配图入库 IPC 消息。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SnapshotAdoptMessage {
    /// 发起点击的快照条目 ID；宿主必须与当前展示文章一致。
    pub item_id: String,
    /// 规范化后的文章内相对目标（`files/...`）；宿主与核心仍会再次严格校验。
    pub dest: String,
}

/// 生成 `window.__ffAdopt.sync` 的幂等载荷：只把当前文章候选配图的真实状态下发。
pub fn adopt_sync_payload(
    item_id: &str,
    statuses: &HashMap<String, ArticleImageState>,
    is_dark: bool,
) -> String {
    let lang = crate::i18n::lang();
    let mut images = serde_json::Map::new();
    for (dest, state) in statuses {
        let value = match state {
            ArticleImageState::Available => "available",
            ArticleImageState::InGallery { .. } => "gallery",
            ArticleImageState::InTrash { .. } => "trash",
            ArticleImageState::Unusable { .. } => "unusable",
        };
        images.insert(dest.clone(), serde_json::Value::String(value.to_string()));
    }
    serde_json::json!({
        "itemId": item_id,
        "dark": is_dark,
        "labels": {
            "add": crate::i18n::translate_for(lang, "＋ 加入图库"),
            "added": crate::i18n::translate_for(lang, "✓ 已加入图库"),
        },
        "images": images,
    })
    .to_string()
}

/// 解析快照页配图入库 IPC；拒绝非本地存储布局、超长与路径逃逸目标。
pub fn parse_adopt_image_message(raw: &str) -> Option<SnapshotAdoptMessage> {
    let value: serde_json::Value = serde_json::from_str(raw).ok()?;
    if value.get("type")?.as_str()? != "adopt-image" {
        return None;
    }
    let item_id = value.get("itemId")?.as_str()?.trim();
    let dest = value.get("dest")?.as_str()?.trim();
    if item_id.is_empty()
        || item_id.len() > 128
        || item_id.contains(['/', '\\', '\0'])
        || item_id.chars().any(|c| c.is_control())
    {
        return None;
    }
    if dest.is_empty()
        || dest.len() > 512
        || !dest.starts_with("files/")
        || dest.contains("..")
        || dest.contains('\\')
        || dest.chars().any(|c| c.is_control())
    {
        return None;
    }
    Some(SnapshotAdoptMessage {
        item_id: item_id.to_string(),
        dest: dest.to_string(),
    })
}

#[cfg(test)]
#[path = "../../../tests/unit/adopt_js_tests.rs"]
mod tests;
