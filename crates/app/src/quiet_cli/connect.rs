//! Quiet 连接：程序发现与手动选择、已有文档搜索、版本恢复。

use super::*;

/// 用户手动选择的 Quiet 程序记录文件（与 `settings.json` 同目录）。
#[cfg(not(target_family = "wasm"))]
fn quiet_bin_note_path() -> Option<PathBuf> {
    crate::settings::config_dir().map(|dir| dir.join("quiet-bin.txt"))
}

/// 记住用户手动选择的 Quiet 程序，下次启动优先使用。
#[cfg(not(target_family = "wasm"))]
pub fn save_quiet_bin(path: &Path) -> Result<(), String> {
    let Some(note) = quiet_bin_note_path() else {
        return Err(crate::i18n::t("无法定位配置目录").into());
    };
    if let Some(parent) = note.parent() {
        std::fs::create_dir_all(parent).map_err(|e| crate::i18n::tf("无法创建配置目录：{e}", &[("e", format!("{}", e))]))?;
    }
    std::fs::write(&note, path.to_string_lossy().as_bytes())
        .map_err(|e| crate::i18n::tf("无法保存 Quiet 程序位置：{e}", &[("e", format!("{}", e))]))
}

#[cfg(not(target_family = "wasm"))]
fn saved_quiet_bin() -> Option<PathBuf> {
    let note = quiet_bin_note_path()?;
    let text = std::fs::read_to_string(note).ok()?;
    let path = PathBuf::from(text.trim());
    path.is_file().then_some(path)
}

/// 探测本机 `quiet` CLI 路径；先看用户手动选择，再查 PATH 与常见安装位置。
#[cfg(not(target_family = "wasm"))]
pub fn find_quiet_bin() -> Option<PathBuf> {
    if let Some(override_val) = std::env::var_os("FULLFOLD_QUIET_CLI") {
        let text = override_val.to_string_lossy().trim().to_string();
        let lower = text.to_ascii_lowercase();
        if matches!(lower.as_str(), "off" | "0" | "false" | "none" | "disabled") {
            return None;
        }
        if !text.is_empty() {
            let path = PathBuf::from(&text);
            return path.is_file().then_some(path);
        }
    }
    if let Some(saved) = saved_quiet_bin() {
        return Some(saved);
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(path_var) = std::env::var("PATH") {
        let sep = if cfg!(windows) { ';' } else { ':' };
        let exe = if cfg!(windows) { "quiet.exe" } else { "quiet" };
        for dir in path_var.split(sep) {
            if !dir.is_empty() {
                candidates.push(PathBuf::from(dir).join(exe));
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = std::env::var_os("HOME") {
            candidates.push(PathBuf::from(home).join(".local/bin/quiet"));
            // 官方安装器默认把 Quiet.app 装到用户级 Applications。
            candidates.push(
                PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
                    .join("Applications/Quiet.app/Contents/MacOS/quiet"),
            );
        }
        candidates.push(PathBuf::from("/Applications/Quiet.app/Contents/MacOS/quiet"));
        candidates.push(PathBuf::from("/opt/homebrew/bin/quiet"));
        candidates.push(PathBuf::from("/usr/local/bin/quiet"));
    }
    #[cfg(target_os = "linux")]
    {
        if let Some(home) = std::env::var_os("HOME") {
            candidates.push(PathBuf::from(home).join(".local/bin/quiet"));
        }
    }
    // Windows 安装包不会把 quiet.exe 加进 PATH，按安装位置兜底。
    #[cfg(target_os = "windows")]
    {
        let mut roots: Vec<PathBuf> = Vec::new();
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            roots.push(PathBuf::from(&local).join("Programs"));
        }
        if let Some(pf) = std::env::var_os("ProgramFiles") {
            roots.push(PathBuf::from(&pf));
        }
        if let Some(pf) = std::env::var_os("ProgramFiles(x86)") {
            roots.push(PathBuf::from(&pf));
        }
        for root in roots {
            for sub in ["quiet.md", "Quiet", "quiet"] {
                candidates.push(root.join(sub).join("quiet.exe"));
            }
        }
    }
    candidates.into_iter().find(|p| p.is_file())
}



/// `quiet find`：按标题/正文搜索已有文档，供失联后重新指定。
#[cfg(not(target_family = "wasm"))]
pub fn search_docs(
    bin: &Path,
    library: Option<&Path>,
    query: &str,
) -> Result<Vec<QuietDocHit>, String> {
    let mut args: Vec<String> = Vec::new();
    if let Some(lib) = library {
        args.push("--library".to_string());
        args.push(lib.to_string_lossy().into_owned());
    }
    args.extend([
        "find".to_string(),
        "--json".to_string(),
        "--limit".to_string(),
        "20".to_string(),
        "--".to_string(),
        query.to_string(),
    ]);
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = run_quiet(bin, &refs, None)?;
    let Some(value) = parse_quiet_json(&out) else {
        return Ok(Vec::new());
    };
    Ok(value
        .get("results")
        .and_then(|r| r.as_array())
        .map(|rows| {
            rows.iter()
                .filter_map(|row| {
                    Some(QuietDocHit {
                        path: row.get("path")?.as_str()?.to_string(),
                        title: row
                            .get("title")
                            .and_then(|v| v.as_str())
                            .unwrap_or_default()
                            .to_string(),
                        rev: row
                            .get("rev")
                            .and_then(|v| v.as_str())
                            .unwrap_or_default()
                            .to_string(),
                    })
                })
                .collect()
        })
        .unwrap_or_default())
}


/// 用 Markdown 覆盖 Quiet 全文（保留 Quiet 自身的历史版本，可再恢复）。
///
/// 删块必须用 `quiet blocks` 提供的稳定 `id`（`b.id`）：`ref` 是「位置+指纹」，
/// 脚本里逐块删除会让后续 ref 漂移，后半篇要么漏删要么报 `stale_ref`。
#[cfg(not(target_family = "wasm"))]
pub fn restore_markdown(
    bin: &Path,
    library: Option<&Path>,
    doc: &str,
    markdown: &str,
) -> Result<String, String> {
    let doc_js = serde_json::to_string(doc).map_err(|e| e.to_string())?;
    let md_js = serde_json::to_string(markdown).map_err(|e| e.to_string())?;
    let script = format!(
        "const d = lib.doc({doc_js});\nfor (const b of d.blocks()) {{ if (b.depth === 0 && b.id) d.remove(b.id); }}\nd.prepend({md_js});\nconsole.log(JSON.stringify({{ok:true}}));\n"
    );
    let mut args: Vec<String> = Vec::new();
    if let Some(lib) = library {
        args.push("--library".to_string());
        args.push(lib.to_string_lossy().into_owned());
    }
    args.extend(["run".to_string(), "-".to_string()]);
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    run_quiet_timeout(
        bin,
        &refs,
        Some(script.as_bytes()),
        std::time::Duration::from_secs(60),
    )
    .map_err(|e| crate::i18n::tf("恢复 Quiet 正文失败：{e}", &[("e", format!("{}", e))]))?;
    info(bin, library, doc)
        .map(|info| info.rev)
        .map_err(|e| crate::i18n::tf("恢复后读取 Quiet 文档信息失败：{e}", &[("e", format!("{}", e))]))
}
