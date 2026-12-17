//! 网页快照正文配图右键菜单桥接：脚本、载荷与 IPC 解析。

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

/// 快照页 → 宿主的配图右键菜单 IPC 消息。
#[derive(Clone, Debug, PartialEq)]
pub struct SnapshotAdoptMessage {
    /// 发起右键的快照条目 ID；宿主必须与当前展示文章一致。
    pub item_id: String,
    /// 规范化后的文章内相对目标（`files/...`）；宿主与核心仍会再次严格校验。
    pub dest: String,
    /// 右键发生位置（快照页客户端逻辑像素）。
    pub x: f32,
    pub y: f32,
}

/// 生成 `window.__ffAdopt.sync` 的幂等载荷：仅下发当前文章真实本地配图白名单。
pub fn adopt_sync_payload(item_id: &str, dests: &[String]) -> String {
    let mut images = serde_json::Map::new();
    for dest in dests {
        let key = crate::image_adopt::canonical_dest_key(dest);
        if !key.is_empty() {
            images.insert(key, serde_json::Value::Bool(true));
        }
    }
    serde_json::json!({
        "itemId": item_id,
        "images": images,
    })
    .to_string()
}

/// 解析快照页配图右键 IPC；拒绝非本地存储布局、超长、越权目标与非法坐标。
pub fn parse_adopt_image_message(raw: &str) -> Option<SnapshotAdoptMessage> {
    let value: serde_json::Value = serde_json::from_str(raw).ok()?;
    if value.get("type")?.as_str()? != "adopt-image-menu" {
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
    let x = value.get("x")?.as_f64()?;
    let y = value.get("y")?.as_f64()?;
    if !x.is_finite() || !y.is_finite() || x.abs() > 1_000_000.0 || y.abs() > 1_000_000.0 {
        return None;
    }
    Some(SnapshotAdoptMessage {
        item_id: item_id.to_string(),
        dest: dest.to_string(),
        x: x as f32,
        y: y as f32,
    })
}

#[cfg(test)]
#[path = "../../../tests/unit/adopt_js_tests.rs"]
mod tests;
