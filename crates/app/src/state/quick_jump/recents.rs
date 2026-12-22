//! ⌘J「最近去过」按图库维度保存，最多 5 条；持久化到独立配置文件，
//! 换库不串台，已删除目标在下次打开时被裁剪。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// 最近去过上限（与需求「最多 5 个」一致）。
pub(crate) const QUICK_JUMP_RECENTS_MAX: usize = 5;
/// 配置文件相对配置目录的文件名；开发版 / 正式版配置目录本身已隔离。
pub(crate) const QUICK_JUMP_RECENTS_FILE: &str = "quick-jump-recents.json";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct QuickJumpRecents {
    by_library: BTreeMap<String, Vec<String>>,
}

impl QuickJumpRecents {
    /// 记录一次成功跳转：去重置顶、截断到 5 条；返回列表是否变化。
    pub(crate) fn record(&mut self, library_key: &str, target_key: &str) -> bool {
        if library_key.trim().is_empty() || target_key.trim().is_empty() {
            return false;
        }
        let list = self
            .by_library
            .entry(library_key.to_string())
            .or_default();
        let before = list.clone();
        list.retain(|key| key != target_key);
        list.insert(0, target_key.to_string());
        list.truncate(QUICK_JUMP_RECENTS_MAX);
        *list != before
    }

    /// 当前图库的最近去过（最新在前）；未记录过返回空切片。
    pub(crate) fn keys(&self, library_key: &str) -> &[String] {
        self.by_library
            .get(library_key)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// 按当前目录有效性裁剪当前图库的最近去过；不触碰其他图库。
    pub(crate) fn prune(&mut self, library_key: &str, valid: impl Fn(&str) -> bool) -> bool {
        let Some(list) = self.by_library.get_mut(library_key) else {
            return false;
        };
        let before = list.len();
        list.retain(|key| valid(key));
        list.truncate(QUICK_JUMP_RECENTS_MAX);
        let changed = list.len() != before;
        if list.is_empty() {
            self.by_library.remove(library_key);
        }
        changed
    }

    pub(crate) fn path_in(config_dir: &Path) -> PathBuf {
        config_dir.join(QUICK_JUMP_RECENTS_FILE)
    }

    fn to_json(&self) -> String {
        let mut libraries = serde_json::Map::new();
        for (library, keys) in &self.by_library {
            if keys.is_empty() {
                continue;
            }
            let values: Vec<serde_json::Value> = keys
                .iter()
                .map(|key| serde_json::Value::String(key.clone()))
                .collect();
            libraries.insert(library.clone(), serde_json::Value::Array(values));
        }
        let root = serde_json::json!({
            "version": 1,
            "libraries": serde_json::Value::Object(libraries),
        });
        root.to_string()
    }

    fn from_json(text: &str) -> Self {
        let Ok(root) = serde_json::from_str::<serde_json::Value>(text) else {
            return Self::default();
        };
        let Some(libraries) = root.get("libraries").and_then(|v| v.as_object()) else {
            return Self::default();
        };
        let mut out = Self::default();
        for (library, value) in libraries {
            if library.trim().is_empty() {
                continue;
            }
            let Some(items) = value.as_array() else {
                continue;
            };
            let mut keys: Vec<String> = Vec::new();
            for item in items {
                let Some(key) = item.as_str() else {
                    continue;
                };
                let key = key.trim();
                if key.is_empty() || keys.iter().any(|existing| existing == key) {
                    continue;
                }
                keys.push(key.to_string());
                if keys.len() >= QUICK_JUMP_RECENTS_MAX {
                    break;
                }
            }
            if !keys.is_empty() {
                out.by_library.insert(library.clone(), keys);
            }
        }
        out
    }

    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn save_to_path(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, self.to_json())
    }

    #[cfg(target_family = "wasm")]
    pub(crate) fn save_to_path(&self, _path: &Path) -> std::io::Result<()> {
        Ok(())
    }

    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn load_from_path(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .map(|text| Self::from_json(&text))
            .unwrap_or_default()
    }

    #[cfg(target_family = "wasm")]
    pub(crate) fn load_from_path(_path: &Path) -> Self {
        Self::default()
    }
}

#[cfg(not(target_family = "wasm"))]
pub(crate) fn load_persisted() -> QuickJumpRecents {
    crate::settings::config_dir()
        .map(|dir| QuickJumpRecents::load_from_path(&QuickJumpRecents::path_in(&dir)))
        .unwrap_or_default()
}

#[cfg(target_family = "wasm")]
pub(crate) fn load_persisted() -> QuickJumpRecents {
    QuickJumpRecents::default()
}
