//! 后台执行「导出剪藏到 Obsidian」：优先官方 CLI，失败/缺失自动无感回退安全直写。

use std::path::{Path, PathBuf};

use fullfold_core::obsidian_export::{
    self, AssetSource, ObsidianNote, ObsidianPlan,
};

use super::{err, Job, Msg, MsgSink, SharedBackend};
use crate::api::{Item, ItemId, ItemKind};

/// 读取库的 `attachmentFolderPath`（读不到就交给导出层回退安全附件目录）。
fn read_attachment_setting(vault_root: &Path) -> Option<String> {
    let text = std::fs::read_to_string(vault_root.join(".obsidian").join("app.json")).ok()?;
    fullfold_core::external_source::attachment_folder_from_app_json(&text)
}

/// 单篇导出：生成计划 → 复制配图 → 优先 CLI 创建 → 失败自动回退安全直写。
///
/// 返回 `(计划, 是否经由 CLI)`；不负责打开笔记，方便调用方与单测控制。
pub(crate) fn write_one_obsidian(
    vault_root: &Path,
    note_folder: &str,
    attachment_raw: Option<&str>,
    note: &ObsidianNote<'_>,
    sources: &[AssetSource],
    cli_bin: Option<&Path>,
) -> Result<(ObsidianPlan, bool), String> {
    let plan = obsidian_export::plan_export(
        vault_root,
        note_folder,
        attachment_raw,
        note,
        sources,
    )?;
    let written_assets = obsidian_export::commit_assets(&plan)?;

    let mut used_cli = false;
    let mut cli_error: Option<String> = None;
    if let Some(bin) = cli_bin {
        match crate::obsidian_cli::create_note(bin, vault_root, &plan.note_rel_no_ext, &plan.markdown)
        {
            Ok(()) => used_cli = true,
            Err(e) => cli_error = Some(e),
        }
    }
    if !used_cli {
        if let Err(e) = obsidian_export::write_note_direct(&plan) {
            for asset in &written_assets {
                let _ = std::fs::remove_file(asset);
            }
            return Err(match cli_error {
                Some(cli) => format!("{e}（CLI 回退原因：{cli}）"),
                None => e,
            });
        }
    }
    Ok((plan, used_cli))
}

/// 把条目转为 Obsidian 导出输入；返回 `(markdown, item_dir, sources, video_error)`。
fn load_item_document(
    backend: &SharedBackend,
    item: &Item,
) -> Result<(String, PathBuf, Vec<AssetSource>), String> {
    match item.kind {
        ItemKind::Article => {
            let article = backend.article(&item.id).map_err(err)?;
            let item_dir = article
                .markdown_path
                .parent()
                .and_then(|p| p.parent())
                .map(Path::to_path_buf)
                .ok_or_else(|| "无法定位条目目录".to_string())?;
            let markdown = std::fs::read_to_string(&article.markdown_path)
                .map_err(|e| format!("读取正文失败：{e}"))?;
            let sources =
                obsidian_export::note_asset_sources(&item_dir, &markdown, item.cover.as_deref());
            Ok((markdown, item_dir, sources))
        }
        ItemKind::Image => {
            let original = backend.original_path(&item.id).map_err(err)?;
            let dir = original
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| PathBuf::from("."));
            let name = original
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "image.png".to_string());
            let key = format!("files/{name}");
            let markdown = format!("![{}]({key})\n", item.title.replace(['[', ']'], " "));
            let sources = vec![AssetSource {
                key,
                path: original,
            }];
            Ok((markdown, dir, sources))
        }
        ItemKind::Video => Err("视频暂不支持导出到 Obsidian".to_string()),
    }
}

fn added_date_text(item: &Item) -> String {
    chrono::DateTime::from_timestamp_millis(item.added_at)
        .map(|dt| dt.format("%Y-%m-%d").to_string())
        .unwrap_or_default()
}

/// 后台分发：桌面端处理 Obsidian 导出 / 列目录 / 新建目录三类任务。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn run_job(backend: Option<&SharedBackend>, tx: &MsgSink, job: Job) {
    match job {
        Job::ObsidianExport {
            ids,
            vault_root,
            note_folder,
            include_highlights,
            open_after,
            title_override,
        } => match backend {
            Some(b) => {
                let backend = b.clone();
                let tx = tx.clone();
                let _ = std::thread::Builder::new()
                    .name("fullfold-obsidian-export".into())
                    .spawn(move || {
                        run_obsidian_export_job(
                            backend,
                            &tx,
                            ids,
                            vault_root,
                            note_folder,
                            include_highlights,
                            open_after,
                            title_override,
                        );
                    });
            }
            None => {
                let _ = tx.send(Msg::ObsidianExportDone(Err("尚未打开图库".into())));
            }
        },
        Job::ObsidianLoadFolders { vault_root } => {
            let result = list_vault_folders(&vault_root);
            let _ = tx.send(Msg::ObsidianFolders {
                vault_root,
                result,
            });
        }
        Job::ObsidianCreateFolder {
            vault_root,
            parent,
            name,
        } => {
            let result = create_vault_folder(&vault_root, &parent, &name);
            let _ = tx.send(Msg::ObsidianFolderCreated {
                vault_root,
                result,
            });
        }
        _ => unreachable!("job dispatched to wrong handler"),
    }
}

/// 批量导出入口：探测一次 CLI，逐篇写入并汇报进度。
#[allow(clippy::too_many_arguments)]
pub(crate) fn export_obsidian_items(
    backend: &SharedBackend,
    ids: &[ItemId],
    vault_root: &Path,
    note_folder: &str,
    include_highlights: bool,
    open_after: bool,
    title_override: Option<&str>,
    progress: &mut dyn FnMut(usize, usize, &str),
) -> Result<String, String> {
    if !vault_root.is_dir() {
        return Err(format!("Obsidian 库目录不存在：{}", vault_root.display()));
    }
    let attachment_raw = read_attachment_setting(vault_root);
    let cli_bin = crate::obsidian_cli::find_obsidian_cli()
        .filter(|bin| crate::obsidian_cli::cli_live(bin));
    let vault_name = vault_root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Obsidian".to_string());

    let total = ids.len();
    let mut ok = 0usize;
    let mut last_rel = String::new();
    let mut last_used_cli = false;
    let mut failures: Vec<String> = Vec::new();
    for (ix, id) in ids.iter().enumerate() {
        let item = match backend.item(id) {
            Ok(item) => item,
            Err(e) => {
                failures.push(format!("{id}：{}", err(e)));
                continue;
            }
        };
        let display_title = if total == 1 {
            title_override
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| item.title.clone())
        } else {
            item.title.clone()
        };
        progress(ix + 1, total, &display_title);
        let (markdown, _item_dir, sources) = match load_item_document(backend, &item) {
            Ok(doc) => doc,
            Err(e) => {
                failures.push(format!("{}：{e}", item.title));
                continue;
            }
        };
        let added = added_date_text(&item);
        let note = ObsidianNote {
            title: &display_title,
            body: &markdown,
            source_url: item.source_url.as_deref(),
            author: item.author.as_deref(),
            published_at: item.published_at.as_deref(),
            tags: &item.tags,
            added_at: Some(added.as_str()),
            note: &item.note,
            cover: item.cover.as_deref(),
            highlights: &item.highlights,
            include_highlights: include_highlights && item.kind == ItemKind::Article,
        };
        match write_one_obsidian(
            vault_root,
            note_folder,
            attachment_raw.as_deref(),
            &note,
            &sources,
            cli_bin.as_deref(),
        ) {
            Ok((plan, used_cli)) => {
                ok += 1;
                last_rel = plan.note_rel.clone();
                last_used_cli = used_cli;
                if open_after {
                    if used_cli {
                        if let Some(bin) = cli_bin.as_deref() {
                            let _ = crate::obsidian_cli::open_note(
                                bin,
                                vault_root,
                                &plan.note_rel,
                            );
                        }
                    }
                    if !used_cli {
                        let uri = crate::obsidian_cli::obsidian_open_uri(&vault_name, &plan.note_rel);
                        let _ = crate::platform::shell::open_obsidian_uri(&uri);
                    }
                }
            }
            Err(e) => failures.push(format!("{}：{e}", item.title)),
        }
    }

    if ok == 0 {
        let detail = failures
            .first()
            .cloned()
            .unwrap_or_else(|| "没有可导出的条目".to_string());
        return Err(detail);
    }
    let mut msg = if total == 1 {
        format!("已导出到 Obsidian（{last_rel}）")
    } else if failures.is_empty() {
        format!("已导出 {ok} 篇到 Obsidian（{vault_name}）")
    } else {
        format!(
            "已导出 {ok} 篇到 Obsidian（{vault_name}），{} 篇失败：{}",
            failures.len(),
            failures.first().cloned().unwrap_or_default()
        )
    };
    if last_used_cli && total == 1 {
        msg.push_str(" · 官方 CLI");
    }
    Ok(msg)
}

/// 后台任务包装：发送进度与完成消息。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn run_obsidian_export_job(
    backend: SharedBackend,
    tx: &MsgSink,
    ids: Vec<ItemId>,
    vault_root: PathBuf,
    note_folder: String,
    include_highlights: bool,
    open_after: bool,
    title_override: Option<String>,
) {
    let progress_tx = tx.clone();
    let mut progress = |done: usize, total: usize, title: &str| {
        let _ = progress_tx.send(Msg::ObsidianExportProgress {
            done,
            total,
            title: title.to_string(),
        });
    };
    let result = export_obsidian_items(
        &backend,
        &ids,
        &vault_root,
        &note_folder,
        include_highlights,
        open_after,
        title_override.as_deref(),
        &mut progress,
    );
    let _ = tx.send(Msg::ObsidianExportDone(result));
}

/// 列出库内可作为存放目录的子文件夹（只读，跳过隐藏目录）。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn list_vault_folders(vault_root: &Path) -> Result<Vec<String>, String> {
    let root = fullfold_core::quiet_gallery::strip_verbatim_path(
        &std::fs::canonicalize(vault_root)
            .map_err(|e| format!("Obsidian 库目录不可用：{e}"))?,
    );
    if !root.is_dir() {
        return Err(format!("Obsidian 库目录不存在：{}", root.display()));
    }
    let mut out: Vec<String> = Vec::new();
    collect_folders(&root, &root, 1, &mut out);
    out.sort_by(|a, b| a.to_lowercase().cmp(&b.to_lowercase()));
    Ok(out)
}

#[cfg(not(target_family = "wasm"))]
fn collect_folders(root: &Path, dir: &Path, depth: usize, out: &mut Vec<String>) {
    if depth > 8 || out.len() >= 1500 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut children: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    children.sort();
    for child in children {
        if out.len() >= 1500 {
            break;
        }
        let Some(name) = child.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            continue;
        };
        if name.starts_with('.')
            || matches!(
                name.to_ascii_lowercase().as_str(),
                "node_modules" | "$recycle.bin" | "system volume information"
            )
        {
            continue;
        }
        if let Ok(rel) = child.strip_prefix(root) {
            let text = rel.to_string_lossy().replace('\\', "/");
            if !text.is_empty() {
                out.push(text);
            }
        }
        collect_folders(root, &child, depth + 1, out);
    }
}

/// 在库内新建一个子文件夹（仅新建，不覆盖已有文件）。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn create_vault_folder(
    vault_root: &Path,
    parent: &str,
    name: &str,
) -> Result<String, String> {
    let clean = name.trim();
    if clean.is_empty() {
        return Err("文件夹名不能为空".to_string());
    }
    if clean.contains(['/', '\\']) || clean == "." || clean == ".." {
        return Err("文件夹名不能包含路径分隔符".to_string());
    }
    let vault = fullfold_core::quiet_gallery::strip_verbatim_path(
        &std::fs::canonicalize(vault_root)
            .map_err(|e| format!("Obsidian 库目录不可用：{e}"))?,
    );
    let parent_path = obsidian_export::safe_vault_subdir(&vault, parent)?;
    let dir = parent_path.join(obsidian_export::sanitize_note_title(clean));
    if dir.exists() {
        return Err("同名文件夹已存在".to_string());
    }
    std::fs::create_dir_all(&dir).map_err(|e| format!("创建文件夹失败：{e}"))?;
    let canonical = fullfold_core::quiet_gallery::strip_verbatim_path(
        &std::fs::canonicalize(&dir).map_err(|e| format!("定位新文件夹失败：{e}"))?,
    );
    if !canonical.starts_with(&vault) {
        let _ = std::fs::remove_dir(&dir);
        return Err("新文件夹越出库根".to_string());
    }
    let rel = dir
        .strip_prefix(&vault)
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_default();
    Ok(rel)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fullfold_core::Highlight;

    fn setup_vault() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let vault = dir.path().join("Vault");
        std::fs::create_dir_all(vault.join(".obsidian")).unwrap();
        std::fs::write(
            vault.join(".obsidian").join("app.json"),
            r#"{"attachmentFolderPath":"assets"}"#,
        )
        .unwrap();
        std::fs::create_dir_all(vault.join("assets")).unwrap();
        (dir, vault)
    }

    #[test]
    fn fallback_direct_write_lands_note_and_assets_without_cli() {
        let (dir, vault) = setup_vault();
        let src_stem = dir.path().join("item").join("files").join("inline");
        std::fs::create_dir_all(&src_stem).unwrap();
        let img = src_stem.join("pic.png");
        std::fs::write(&img, b"png-bytes").unwrap();
        let sources = vec![AssetSource {
            key: "files/inline/pic.png".into(),
            path: img.clone(),
        }];
        let highlights = vec![Highlight {
            id: "hl1".into(),
            start: 0,
            end: 2,
            quote: "引用".into(),
            color: "blue".into(),
            note: "批注".into(),
            created_at: 0,
        }];
        let note = ObsidianNote {
            title: "剪藏标题",
            body: "正文\n\n![p](files/inline/pic.png)\n",
            source_url: Some("https://example.com/a"),
            author: Some("alice"),
            published_at: Some("2026-01-02"),
            tags: &["tech".to_string()],
            added_at: Some("2026-01-03"),
            note: "",
            cover: None,
            highlights: &highlights,
            include_highlights: true,
        };
        // 缺失的 CLI 路径应自动无感回退直写。
        let missing = dir.path().join("no-such-cli");
        let (plan, used_cli) = write_one_obsidian(
            &vault,
            "Inbox",
            Some("assets"),
            &note,
            &sources,
            Some(&missing),
        )
        .unwrap();
        assert!(!used_cli);
        assert!(plan.note_path.is_file());
        assert!(vault.join("assets").join("pic.png").is_file());
        let md = std::fs::read_to_string(&plan.note_path).unwrap();
        assert!(md.contains("title: \"剪藏标题\""));
        assert!(md.contains("**蓝**"));
        assert!(md.contains("../assets/pic.png"));

        // 第二次导出不能覆盖旧文件。
        let (again, _) =
            write_one_obsidian(&vault, "Inbox", Some("assets"), &note, &sources, None).unwrap();
        assert_ne!(plan.note_path, again.note_path);
        assert!(again.assets[0].name.starts_with("pic-2"));
        assert!(plan.note_path.is_file());
    }

    #[test]
    fn folder_scan_and_create_stay_inside_vault() {
        let (_dir, vault) = setup_vault();
        std::fs::create_dir_all(vault.join("Inbox").join("Clippings")).unwrap();
        std::fs::create_dir_all(vault.join(".obsidian").join("plugins")).unwrap();
        let folders = list_vault_folders(&vault).unwrap();
        assert!(folders.contains(&"Inbox".to_string()));
        assert!(folders.contains(&"Inbox/Clippings".to_string()));
        assert!(!folders.iter().any(|f| f.starts_with(".obsidian")));

        let created = create_vault_folder(&vault, "Inbox", "新目录").unwrap();
        assert_eq!(created, "Inbox/新目录");
        assert!(vault.join("Inbox").join("新目录").is_dir());
        assert!(create_vault_folder(&vault, "Inbox", "新目录").is_err());
        assert!(create_vault_folder(&vault, "..", "outside").is_err());
    }
}
