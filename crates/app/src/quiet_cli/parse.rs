//! Quiet CLI JSON output parsing.

use super::{QuietFolder, QuietLibrary};

/// `quiet new --json --open` 会输出多行 JSON；重名时新文档真实路径在
/// `changes[*].path`，`path` 仍是旧名。逐行解析，优先取 created 的 path。
#[cfg(not(target_family = "wasm"))]
#[doc(hidden)]
pub fn extract_created_path(stdout: &str) -> Option<String> {
    // `--json --open` 是 NDJSON，个别命令是美化过的多行 JSON：用流式解析统一处理。
    let mut values: Vec<serde_json::Value> = Vec::new();
    let stream = serde_json::Deserializer::from_str(stdout).into_iter::<serde_json::Value>();
    for value in stream.flatten() {
        values.push(value);
    }
    if values.is_empty() {
        // 输出被截断/夹杂日志时退回逐行解析。
        for line in stdout.lines() {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(line.trim()) {
                values.push(v);
            }
        }
    }
    let mut fallback: Option<String> = None;
    for v in values {
        if let Some(changes) = v.get("changes").and_then(|c| c.as_array()) {
            for change in changes {
                let action = change.get("action").and_then(|a| a.as_str()).unwrap_or("");
                if let Some(path) = change.get("path").and_then(|p| p.as_str()) {
                    if !path.is_empty() {
                        if action == "created" {
                            return Some(path.to_string());
                        }
                        if fallback.is_none() {
                            fallback = Some(path.to_string());
                        }
                    }
                }
            }
        }
        if fallback.is_none() {
            if let Some(path) = v.get("path").and_then(|p| p.as_str()) {
                if !path.is_empty() {
                    fallback = Some(path.to_string());
                }
            }
        }
    }
    fallback
}

#[cfg(not(target_family = "wasm"))]
#[doc(hidden)]
pub fn parse_libraries_json(text: &str) -> Result<Vec<QuietLibrary>, String> {
    let v: serde_json::Value =
        serde_json::from_str(text).map_err(|e| crate::i18n::tf("解析 quiet folders JSON 失败：{e}", &[("e", format!("{}", e))]))?;
    let arr = v
        .get("folders")
        .and_then(|f| f.as_array())
        .ok_or_else(|| crate::i18n::t("quiet folders 输出缺少 folders 数组").to_string())?;
    let mut out = Vec::new();
    for item in arr {
        let name = item
            .get("name")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string();
        let path = item
            .get("path")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string();
        if name.is_empty() {
            continue;
        }
        out.push(QuietLibrary {
            name,
            path,
            is_default: item
                .get("default")
                .and_then(|x| x.as_bool())
                .unwrap_or(false),
            available: item
                .get("available")
                .and_then(|x| x.as_bool())
                .unwrap_or(true),
        });
    }
    Ok(out)
}

#[cfg(not(target_family = "wasm"))]
#[doc(hidden)]
pub fn parse_folders_json(text: &str, library_name: &str) -> Result<Vec<QuietFolder>, String> {
    let v: serde_json::Value =
        serde_json::from_str(text).map_err(|e| crate::i18n::tf("解析 quiet ls JSON 失败：{e}", &[("e", format!("{}", e))]))?;
    let arr = v
        .as_array()
        .ok_or_else(|| crate::i18n::t("quiet ls 输出不是数组").to_string())?;
    let prefix = format!("{library_name}/");
    let mut out = Vec::new();
    for item in arr {
        let path = item
            .get("path")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string();
        if path.is_empty() {
            continue;
        }
        let title = item
            .get("title")
            .and_then(|x| x.as_str())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| path.rsplit('/').next().unwrap_or(&path).to_string());
        let rel = path.strip_prefix(&prefix).unwrap_or(&path);
        let depth = rel.matches('/').count();
        out.push(QuietFolder { path, title, depth });
    }
    Ok(out)
}
