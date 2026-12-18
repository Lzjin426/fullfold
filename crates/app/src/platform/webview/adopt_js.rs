//! 网页快照正文配图右键菜单桥接：脚本、载荷与 IPC 解析。

use std::collections::HashMap;

use crate::api::ArticleImageState;

use super::adopt_js_script::ADOPT_IMAGE_JS_TEMPLATE;
use super::protocol::LOCAL_SRC_PREFIXES;

/// 注入到快照页的配图右键脚本（只认本条目本地协议真实配图白名单）。
pub fn adopt_image_js() -> String {
    let prefixes = LOCAL_SRC_PREFIXES
        .iter()
        .map(|prefix| format!("'{prefix}'"))
        .collect::<Vec<_>>()
        .join(", ");
    ADOPT_IMAGE_JS_TEMPLATE.replace("__LOCAL_PREFIXES__", &prefixes)
}

/// 快照页 → 宿主的配图加入图库 IPC 消息（快照内一次性菜单点击）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SnapshotAdoptMessage {
    /// 发起点击的快照条目 ID；宿主必须与当前展示文章一致。
    pub item_id: String,
    /// 规范化后的文章内相对目标（`files/...`）；宿主与核心仍会再次严格校验。
    pub dest: String,
}

/// 快照页内配图菜单开合状态回报（仅用于诊断与过期目标防御）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SnapshotMenuStateMessage {
    pub open: bool,
    pub item_id: String,
    pub dest: String,
}

/// 生成 `window.__ffAdopt.sync` 的幂等载荷：当前文章真实本地配图白名单、状态、文案与主题。
pub fn adopt_sync_payload(
    item_id: &str,
    dests: &[String],
    statuses: &HashMap<String, ArticleImageState>,
    is_dark: bool,
) -> String {
    let lang = crate::i18n::lang();
    let mut images = serde_json::Map::new();
    for dest in dests {
        let key = crate::image_adopt::canonical_dest_key(dest);
        if key.is_empty() {
            continue;
        }
        let value = match statuses.get(&key) {
            Some(ArticleImageState::InGallery { .. }) => "gallery",
            Some(ArticleImageState::InGalleryUnlinked { .. }) => "unlinked",
            Some(ArticleImageState::InTrash { .. }) => "trash",
            Some(ArticleImageState::Unusable { .. }) => "unusable",
            Some(ArticleImageState::Available) | None => "available",
        };
        images.insert(key, serde_json::Value::String(value.to_string()));
    }
    serde_json::json!({
        "itemId": item_id,
        "dark": is_dark,
        "labels": {
            "add": crate::i18n::translate_for(lang, "＋ 加入图库"),
            "added": crate::i18n::translate_for(lang, "✓ 已加入图库"),
            "unlinked": crate::i18n::translate_for(lang, "补记出处"),
        },
        "images": images,
    })
    .to_string()
}

fn parse_item_dest(value: &serde_json::Value) -> Option<(String, String)> {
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
    Some((item_id.to_string(), dest.to_string()))
}

/// 解析快照页配图加入图库 IPC；拒绝非本地存储布局、超长与越权目标。
pub fn parse_adopt_image_message(raw: &str) -> Option<SnapshotAdoptMessage> {
    let value: serde_json::Value = serde_json::from_str(raw).ok()?;
    if value.get("type")?.as_str()? != "adopt-image" {
        return None;
    }
    let (item_id, dest) = parse_item_dest(&value)?;
    Some(SnapshotAdoptMessage { item_id, dest })
}

/// 解析快照页内配图菜单开合状态 IPC；同样执行条目与目标校验。
pub fn parse_snapshot_menu_state_message(raw: &str) -> Option<SnapshotMenuStateMessage> {
    let value: serde_json::Value = serde_json::from_str(raw).ok()?;
    if value.get("type")?.as_str()? != "adopt-image-menu-state" {
        return None;
    }
    let open = value.get("open")?.as_bool()?;
    let (item_id, dest) = parse_item_dest(&value)?;
    Some(SnapshotMenuStateMessage {
        open,
        item_id,
        dest,
    })
}

#[cfg(test)]
#[path = "../../../tests/unit/adopt_js_tests.rs"]
mod tests;
