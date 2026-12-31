//! 后台执行「导出剪藏到 Obsidian」：优先官方 CLI，失败/缺失自动无感回退安全直写。

use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};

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
    let mut plan = obsidian_export::plan_export(
        vault_root,
        note_folder,
        attachment_raw,
        note,
        sources,
    )?;
    if plan.markdown.contains("<img") || plan.markdown.contains("<IMG") {
        let base = plan.note_path.parent().unwrap_or(vault_root);
        let prefix = plan.attachment_dir.strip_prefix(base).ok().map(|p| p.to_string_lossy().replace('\\', "/"));
        if let Some(dir_rel) = prefix {
            for a in &plan.assets {
                let link = if dir_rel.is_empty() { a.name.clone() } else { format!("{dir_rel}/{}", a.name) };
                for (q, old) in [('"', a.key.as_str()), ('\'', a.key.as_str())] {
                    plan.markdown = plan.markdown
                        .replace(&format!("src={q}{old}{q}"), &format!("src={q}{link}{q}"))
                        .replace(&format!("src={q}./{old}{q}"), &format!("src={q}{link}{q}"));
                }
            }
        }
    }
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
                Some(cli) => crate::i18n::tf("{e}（CLI 回退原因：{cli}）", &[("e", format!("{}", e)), ("cli", format!("{}", cli))]),
                None => e,
            });
        }
    }
    Ok((plan, used_cli))
}

/// 规范化正文/元数据中的本地配图路径：仅接受 `files/` 下且无越界成分的相对路径。
fn normalize_local_file_key(raw: &str) -> Option<String> {
    let mut s = raw.trim();
    s = s.strip_prefix('<').and_then(|v| v.strip_suffix('>')).map(str::trim)
        .or_else(|| s.split_once(char::is_whitespace).map(|(h, _)| h.trim()))
        .unwrap_or(s);
    s = s.split('#').next().unwrap_or(s).split('?').next().unwrap_or(s);
    let normalized = s.replace('\\', "/");
    let rel = normalized.strip_prefix("./").unwrap_or(&normalized);
    if !rel.starts_with("files/") || rel.ends_with('/') { return None; }
    let bad = Path::new(rel).components().any(|c| matches!(c, Component::ParentDir | Component::RootDir | Component::Prefix(_)));
    (!bad).then(|| rel.to_string())
}

/// 从 Markdown 中提取 `![](...)` 与 `<img src="...">` 引用的本地 `files/` 路径与远程图片 URL。
fn markdown_image_refs(markdown: &str) -> (Vec<String>, Vec<String>) {
    let (mut local, mut remote, bytes, mut i) = (Vec::new(), Vec::new(), markdown.as_bytes(), 0);
    let mut push = |raw: &str| {
        if let Some(k) = normalize_local_file_key(raw) { local.push(k); return; }
        let t = raw.trim().trim_start_matches('<').trim_end_matches('>').split_whitespace().next().unwrap_or("");
        if t.starts_with("http://") || t.starts_with("https://") { remote.push(t.to_string()); }
    };
    while i < bytes.len() {
        if bytes[i] == b'!' && bytes.get(i + 1) == Some(&b'[') {
            if let Some(cb) = markdown[i + 2..].find("](") {
                let start = i + 4 + cb;
                if let Some(cp) = markdown[start..].find(')') {
                    push(&markdown[start..start + cp]);
                    i = start + cp + 1;
                    continue;
                }
            }
        } else if bytes[i] == b'<' && markdown[i..].get(..4).is_some_and(|p| p.eq_ignore_ascii_case("<img")) {
            if let Some(end) = markdown[i..].find('>') {
                let tag = &markdown[i..i + end];
                if let Some(pos) = tag.to_ascii_lowercase().find("src=") {
                    let rest = tag[pos + 4..].trim_start();
                    let val = rest.strip_prefix('"').and_then(|r| r.split('"').next())
                        .or_else(|| rest.strip_prefix('\'').and_then(|r| r.split('\'').next()))
                        .or_else(|| rest.split_whitespace().next());
                    if let Some(v) = val { push(v); }
                }
                i += end + 1;
                continue;
            }
        }
        i += 1;
    }
    (local, remote)
}

/// 补充收集 `files/` 下本地内联图，并返回 `(缺失本地图数, 未下载仅保留链接数)`。
fn collect_extra_article_assets(
    item_dir: &Path, markdown: &str, inline_images: &[crate::api::InlineImage], failed_images: &[String], sources: &mut Vec<AssetSource>,
) -> (usize, usize) {
    let mut seen: HashSet<String> = sources.iter().map(|s| s.key.clone()).collect();
    let mut missing: HashSet<String> = HashSet::new();
    let (local_refs, remote_refs) = markdown_image_refs(markdown);
    for key in inline_images.iter().filter_map(|i| normalize_local_file_key(&i.path)).chain(local_refs) {
        if !seen.contains(&key) {
            let path = item_dir.join(&key);
            if path.is_file() { seen.insert(key.clone()); sources.push(AssetSource { key, path }); }
            else { missing.insert(key); }
        }
    }
    let remote: HashSet<String> = remote_refs.into_iter()
        .chain(failed_images.iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()))
        .collect();
    (missing.len(), remote.len())
}

/// 把条目转为 Obsidian/文件夹导出输入；返回 `(markdown, item_dir, sources, missing_local, remote_links)`。
fn load_item_document(
    backend: &SharedBackend, item: &Item, plain_folder: bool, target_lang: Option<&str>,
) -> Result<(String, PathBuf, Vec<AssetSource>, usize, usize, bool), String> {
    match item.kind {
        ItemKind::Article => {
            let article = backend.article(&item.id).map_err(err)?;
            let item_dir = article
                .markdown_path
                .parent()
                .and_then(|p| p.parent())
                .map(Path::to_path_buf)
                .ok_or_else(|| crate::i18n::t("无法定位条目目录").to_string())?;
            let quarantined = article.quarantine.is_some();
            let markdown = match (quarantined, target_lang) {
                (true, _) => fullfold_core::quarantine_notice_markdown(),
                (false, Some(lang)) => match backend
                    .article_markdown_for_export(&item.id, true, lang)
                    .map_err(err)?
                {
                    Some(markdown) => markdown,
                    None => backend.article_markdown(&item.id).map_err(err)?,
                },
                (false, None) => backend.article_markdown(&item.id).map_err(err)?,
            };
            if quarantined { return Ok((markdown, item_dir, Vec::new(), 0, 0, true)); }
            let mut sources =
                obsidian_export::note_asset_sources(&item_dir, &markdown, item.cover.as_deref());
            let (missing, remote) = collect_extra_article_assets(
                &item_dir, &markdown, &item.inline_images, &item.failed_images, &mut sources,
            );
            Ok((markdown, item_dir, sources, missing, remote, false))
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
            Ok((markdown, dir, sources, 0, 0, false))
        }
        ItemKind::Video => Err(crate::i18n::t(if plain_folder {
            "视频暂不支持导出到文件夹"
        } else {
            "视频暂不支持导出到 Obsidian"
        })
        .to_string()),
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
            plain_folder,
            target_lang,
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
                            plain_folder,
                            target_lang,
                        );
                    });
            }
            None => {
                let _ = tx.send(Msg::ObsidianExportDone(Err(crate::i18n::t("尚未打开图库").into())));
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
    backend: &SharedBackend, ids: &[ItemId], vault_root: &Path, note_folder: &str,
    include_highlights: bool, open_after: bool, title_override: Option<&str>,
    plain_folder: bool, target_lang: Option<&str>, progress: &mut dyn FnMut(usize, usize, &str),
) -> Result<String, String> {
    let cli_bin = if plain_folder {
        None
    } else {
        crate::obsidian_cli::find_obsidian_cli()
            .filter(|bin| crate::obsidian_cli::cli_live(bin))
    };
    let vault_name = vault_root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Obsidian".to_string());
    let mut opener = |note_rel: &str, used_cli: bool| {
        if plain_folder {
            let _ = crate::platform::shell::open_path(vault_root);
        } else if used_cli {
            if let Some(bin) = cli_bin.as_deref() {
                let _ = crate::obsidian_cli::open_note(bin, vault_root, note_rel);
            }
        } else {
            let uri = crate::obsidian_cli::obsidian_open_uri(&vault_name, note_rel);
            let _ = crate::platform::shell::open_obsidian_uri(&uri);
        }
    };
    export_obsidian_items_with(
        backend,
        ids,
        vault_root,
        note_folder,
        include_highlights,
        open_after,
        title_override,
        plain_folder,
        target_lang,
        cli_bin.as_deref(),
        progress,
        &mut opener,
    )
}

/// 可注入 CLI 与打开回调的批量导出实现（便于单测断言批量只打开一次）。
#[allow(clippy::too_many_arguments)]
fn export_obsidian_items_with(
    backend: &SharedBackend, ids: &[ItemId], vault_root: &Path, note_folder: &str,
    include_highlights: bool, open_after: bool, title_override: Option<&str>,
    plain_folder: bool, target_lang: Option<&str>, cli_bin: Option<&Path>,
    progress: &mut dyn FnMut(usize, usize, &str), open_note: &mut dyn FnMut(&str, bool),
) -> Result<String, String> {
    if !vault_root.is_dir() {
        return Err(crate::i18n::tf(
            if plain_folder {
                "导出目录不存在：{}"
            } else {
                "Obsidian 库目录不存在：{}"
            },
            &[("0", format!("{}", vault_root.display()))],
        ));
    }
    let attachment_raw = if plain_folder {
        Some("assets".to_string())
    } else {
        read_attachment_setting(vault_root)
    };
    let vault_name = vault_root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Obsidian".to_string());

    let total = ids.len();
    let (mut ok, mut written_images, mut missing_images, mut remote_images, mut quarantined) =
        (0usize, 0usize, 0usize, 0usize, 0usize);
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
        let (markdown, _item_dir, sources, item_missing, item_remote, item_quarantined) =
            match load_item_document(backend, &item, plain_folder, target_lang) {
                Ok(doc) => doc,
                Err(e) => {
                    failures.push(format!("{}：{e}", item.title));
                    continue;
                }
            };
        if item_quarantined { quarantined += 1; }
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
            cli_bin,
        ) {
            Ok((plan, used_cli)) => {
                ok += 1;
                written_images += plan.assets.len();
                missing_images += item_missing;
                remote_images += item_remote;
                last_rel = plan.note_rel;
                last_used_cli = used_cli;
            }
            Err(e) => failures.push(format!("{}：{e}", item.title)),
        }
    }

    if ok == 0 {
        let detail = failures
            .first()
            .cloned()
            .unwrap_or_else(|| crate::i18n::t("没有可导出的条目").to_string());
        return Err(detail);
    }
    // 批量导出只在全部结束后打开最后成功的一篇，绝不逐篇弹窗。
    if open_after && !last_rel.is_empty() {
        open_note(&last_rel, last_used_cli);
    }
    let mut msg = if plain_folder {
        if total == 1 {
            crate::i18n::tf("已导出到文件夹（{last_rel}）", &[("last_rel", last_rel.clone())])
        } else if failures.is_empty() {
            crate::i18n::tf(
                "已导出 {ok} 篇到文件夹（{folder}）",
                &[("ok", ok.to_string()), ("folder", vault_name.clone())],
            )
        } else {
            crate::i18n::tf(
                "已导出 {ok} 篇到文件夹（{folder}），{fail} 篇失败：{reason}",
                &[
                    ("ok", ok.to_string()),
                    ("folder", vault_name.clone()),
                    ("fail", failures.len().to_string()),
                    ("reason", failures.first().cloned().unwrap_or_default()),
                ],
            )
        }
    } else if total == 1 {
        crate::i18n::tf("已导出到 Obsidian（{last_rel}）", &[("last_rel", format!("{}", last_rel))])
    } else if failures.is_empty() {
        crate::i18n::tf("已导出 {ok} 篇到 Obsidian（{vault_name}）", &[("ok", format!("{}", ok)), ("vault_name", format!("{}", vault_name))])
    } else {
        crate::i18n::tf("已导出 {ok} 篇到 Obsidian（{vault_name}），{} 篇失败：{}", &[("ok", format!("{}", ok)), ("vault_name", format!("{}", vault_name)), ("0", format!("{}", failures.len())), ("1", format!("{}", failures.first().cloned().unwrap_or_default()))])
    };
    if plain_folder && (missing_images > 0 || remote_images > 0) {
        let (w, r, m) = (written_images.to_string(), remote_images.to_string(), missing_images.to_string());
        let stats = match (remote_images > 0, missing_images > 0) {
            (true, false) => crate::i18n::tf("已写 {written} 张本地图，{remote} 张仅留链接", &[("written", w), ("remote", r)]),
            (false, true) => crate::i18n::tf("已写 {written} 张本地图，{missing} 张缺失", &[("written", w), ("missing", m)]),
            (true, true) => crate::i18n::tf("写 {written} 本地、{remote} 链接、{missing} 缺失", &[("written", w), ("remote", r), ("missing", m)]),
            (false, false) => String::new(),
        };
        if !stats.is_empty() {
            msg.push_str("；");
            msg.push_str(&stats);
        }
    } else if missing_images > 0 {
        msg.push_str(&crate::i18n::tf(
            "（另有 {n} 张缺失图片未导出）",
            &[("n", missing_images.to_string())],
        ));
    }
    if last_used_cli && total == 1 {
        msg.push_str(crate::i18n::t(" · 官方 CLI"));
    }
    if quarantined > 0 {
        msg.push_str(&crate::i18n::tf(
            "；{n} 篇旧剪藏内容已隔离，请重新剪藏",
            &[("n", quarantined.to_string())],
        ));
    }
    Ok(msg)
}

/// 后台任务包装：发送进度与完成消息。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn run_obsidian_export_job(
    backend: SharedBackend, tx: &MsgSink, ids: Vec<ItemId>, vault_root: PathBuf,
    note_folder: String, include_highlights: bool, open_after: bool,
    title_override: Option<String>, plain_folder: bool, target_lang: Option<String>,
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
        plain_folder,
        target_lang.as_deref(),
        &mut progress,
    );
    let _ = tx.send(Msg::ObsidianExportDone(result));
}

/// 列出库内可作为存放目录的子文件夹（只读，跳过隐藏目录）。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn list_vault_folders(vault_root: &Path) -> Result<Vec<String>, String> {
    let root = fullfold_core::quiet_gallery::strip_verbatim_path(
        &std::fs::canonicalize(vault_root)
            .map_err(|e| crate::i18n::tf("Obsidian 库目录不可用：{e}", &[("e", format!("{}", e))]))?,
    );
    if !root.is_dir() {
        return Err(crate::i18n::tf("Obsidian 库目录不存在：{}", &[("0", format!("{}", root.display()))]));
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
        return Err(crate::i18n::t("文件夹名不能为空").to_string());
    }
    if clean.contains(['/', '\\']) || clean == "." || clean == ".." {
        return Err(crate::i18n::t("文件夹名不能包含路径分隔符").to_string());
    }
    let vault = fullfold_core::quiet_gallery::strip_verbatim_path(
        &std::fs::canonicalize(vault_root)
            .map_err(|e| crate::i18n::tf("Obsidian 库目录不可用：{e}", &[("e", format!("{}", e))]))?,
    );
    let parent_path = obsidian_export::safe_vault_subdir(&vault, parent)?;
    let dir = parent_path.join(obsidian_export::sanitize_note_title(clean));
    if dir.exists() {
        return Err(crate::i18n::t("同名文件夹已存在").to_string());
    }
    std::fs::create_dir_all(&dir).map_err(|e| crate::i18n::tf("创建文件夹失败：{e}", &[("e", format!("{}", e))]))?;
    let canonical = fullfold_core::quiet_gallery::strip_verbatim_path(
        &std::fs::canonicalize(&dir).map_err(|e| crate::i18n::tf("定位新文件夹失败：{e}", &[("e", format!("{}", e))]))?,
    );
    if !canonical.starts_with(&vault) {
        let _ = std::fs::remove_dir(&dir);
        return Err(crate::i18n::t("新文件夹越出库根").to_string());
    }
    let rel = dir
        .strip_prefix(&vault)
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_default();
    Ok(rel)
}

#[cfg(test)]
#[path = "obsidian_export_assets_tests.rs"]
mod assets_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use fullfold_core::{
        Backend, CaptureArticle, CaptureKind, CapturePayload, CaptureSource, Fullfold, Highlight,
    };
    use std::sync::Arc;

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
        let highlights = vec![Highlight { prefix: String::new(), style: Default::default(), suffix: String::new(), 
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
        assert!(md.contains("**天空蓝**"));
        assert!(md.contains("../assets/pic.png"));

        // 第二次导出不能覆盖旧文件。
        let (again, _) =
            write_one_obsidian(&vault, "Inbox", Some("assets"), &note, &sources, None).unwrap();
        assert_ne!(plan.note_path, again.note_path);
        assert!(again.assets[0].name.starts_with("pic-2"));
        assert!(plan.note_path.is_file());
    }

    #[test]
    fn frontmatter_keeps_original_title_punctuation() {
        let (_dir, vault) = setup_vault();
        let note = ObsidianNote {
            title: "A/B: 标题?",
            body: "正文",
            source_url: None,
            author: None,
            published_at: None,
            tags: &[],
            added_at: Some("2026-01-03"),
            note: "",
            cover: None,
            highlights: &[],
            include_highlights: true,
        };
        let (plan, _) = write_one_obsidian(&vault, "", None, &note, &[], None).unwrap();
        assert!(
            plan.note_path.ends_with("A B 标题.md"),
            "文件名应清洗非法字符：{}",
            plan.note_path.display()
        );
        let md = std::fs::read_to_string(&plan.note_path).unwrap();
        assert!(
            md.contains("title: \"A/B: 标题?\""),
            "frontmatter 应保留原始标点：{md}"
        );
    }

    fn seed_article(backend: &SharedBackend, title: &str) -> ItemId {
        let payload = CapturePayload {
            kind: CaptureKind::Article,
            source: CaptureSource {
                url: format!("https://example.com/{title}"),
                title: title.to_string(),
                site: "example.com".to_string(),
                ..Default::default()
            },
            article: Some(CaptureArticle {
                markdown: format!("# {title}\n\n正文内容"),
                html: format!("<article><h1>{title}</h1></article>"),
                ..Default::default()
            }),
            ..Default::default()
        };
        let report = backend.save_capture(&payload, &mut |_| {}).unwrap();
        report.items.into_iter().next().unwrap()
    }

    #[test]
    fn batch_export_opens_last_note_only_once() {
        let dir = tempfile::tempdir().unwrap();
        let lib = dir.path().join("lib");
        let backend: SharedBackend = Arc::new(Fullfold::open(&lib).unwrap());
        let ids = vec![
            seed_article(&backend, "第一篇"),
            seed_article(&backend, "第二篇"),
        ];
        let vault = dir.path().join("Vault");
        std::fs::create_dir_all(&vault).unwrap();
        let mut opens: Vec<(String, bool)> = Vec::new();
        let mut opener = |note_rel: &str, used_cli: bool| {
            opens.push((note_rel.to_string(), used_cli));
        };
        let mut progress = |_: usize, _: usize, _: &str| {};
        let msg = export_obsidian_items_with(
            &backend,
            &ids,
            &vault,
            "",
            true,
            true,
            None,
            false,
            None,
            None,
            &mut progress,
            &mut opener,
        )
        .unwrap();
        assert_eq!(opens.len(), 1, "批量导出只应打开一次，实际：{opens:?}");
        assert!(opens[0].0.contains("第二篇"), "{opens:?}");
        assert!(!opens[0].1);
        assert!(vault.join("第一篇.md").is_file());
        assert!(vault.join("第二篇.md").is_file());
        assert!(msg.contains("已导出 2 篇"), "{msg}");

        let (plain_dir, mut plain_opens) = (dir.path().join("PlainOut"), 0usize);
        std::fs::create_dir_all(&plain_dir).unwrap();
        let plain_msg = export_obsidian_items_with(
            &backend, &ids[..1], &plain_dir, "", true, true, None, true, None, None, &mut progress, &mut |_, _| plain_opens += 1,
        ).unwrap();
        assert!(plain_dir.join("第一篇.md").is_file() && plain_msg.contains("已导出到文件夹") && plain_opens == 1);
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
