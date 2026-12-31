//! Quiet.md XML 导出与双向同步逻辑（从 `bg` 拆出，专注批注锚定、资产暂存与版本扫描）。

use std::path::PathBuf;
#[cfg(not(target_family = "wasm"))]
use std::sync::atomic::{AtomicUsize, Ordering};
#[cfg(not(target_family = "wasm"))]
use std::sync::Mutex;

use crate::api::QuietDoc;
#[cfg(not(target_family = "wasm"))]
use crate::api::*;
#[cfg(not(target_family = "wasm"))]
use crate::quiet_cli;

#[cfg(not(target_family = "wasm"))]
use super::{err, Msg, MsgSink, SharedBackend};

/// 每次资产落盘都取一个全局序号，同一纳秒内重复导出也不会互相覆盖。
#[cfg(not(target_family = "wasm"))]
static ASSET_SEQ: AtomicUsize = AtomicUsize::new(0);

/// 实时推送与启动扫描可能同时推同一篇文档：进程级串行化，避免同一批注被重复评论。
#[cfg(not(target_family = "wasm"))]
static QUIET_PUSH_LOCK: Mutex<()> = Mutex::new(());

/// 批量导出到 Quiet：文章走 DocxXML（原位 4 色高亮 + 原生批注），图片仍走 Markdown。
#[allow(clippy::too_many_arguments)]
#[cfg(not(target_family = "wasm"))]
#[doc(hidden)]
pub fn quiet_import(
    backend: &SharedBackend,
    bin: &std::path::Path,
    ids: &[ItemId],
    target_in: &str,
    title_override: Option<&str>,
    include_highlights: bool,
    open_after: bool,
    library_root: Option<&std::path::Path>,
    cli_library: Option<&std::path::Path>,
    relink: bool,
    target_lang: Option<&str>,
    progress: &mut dyn FnMut(usize, usize, &str),
) -> std::result::Result<String, String> {
    let multi = ids.len() > 1;
    let total = ids.len();
    let mut failed: Vec<(String, String)> = Vec::new();
    let mut ok = 0usize;
    let mut skipped_linked = 0usize;
    let mut last_ok: Option<String> = None;
    for (ix, id) in ids.iter().enumerate() {
        let item = match backend.item(id) {
            Ok(item) => item,
            Err(e) => {
                failed.push((id.clone(), err(e)));
                continue;
            }
        };
        progress(ix + 1, total, &item.title);
        // 已关联 Quiet 的文章不重复建文档：打开/解除关联走详情入口。
        // 失联后的「重新关联」是例外：按用户意图新建文档并覆盖旧指针。
        if item.kind == ItemKind::Article && item.quiet_doc.is_some() && !relink {
            skipped_linked += 1;
            continue;
        }
        let title = if !multi {
            title_override
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| item.title.clone())
        } else {
            item.title.clone()
        };
        if item.kind != ItemKind::Article {
            // 图片条目没有正文 XML：沿用 Markdown 导入（同名库场景同样透传 cli_library）。
            let markdown_res = match target_lang {
                Some(lang) => backend.export_quiet_markdown_bilingual(id, include_highlights, lang),
                None => backend.export_quiet_markdown(id, include_highlights),
            };
            let result = markdown_res
                .map_err(err)
                .and_then(|exp| {
                    quiet_cli::export_rich_doc_impl(
                        bin,
                        cli_library,
                        &title,
                        &exp.markdown,
                        target_in,
                        false,
                    )
                });
            match result {
                Ok(path) => {
                    ok += 1;
                    last_ok = Some(path);
                }
                Err(e) => failed.push((title, e)),
            }
            continue;
        }

        let export_res = match target_lang {
            Some(lang) => backend.export_quiet_docxml_bilingual(id, include_highlights, lang),
            None => backend.export_quiet_docxml(id, include_highlights),
        };
        let export = match export_res {
            Ok(export) => export,
            Err(e) => {
                failed.push((title, err(e)));
                continue;
            }
        };
        if export.quarantine.is_some() {
            failed.push((
                title,
                format!(
                    "{}。{}",
                    crate::i18n::t(fullfold_core::QUARANTINE_NOTICE_TITLE),
                    crate::i18n::t(fullfold_core::QUARANTINE_NOTICE_BODY)
                ),
            ));
            continue;
        }
        let clean_title = quiet_cli::sanitize_quiet_title(&title);
        let xml = replace_xml_title(&export.xml, &clean_title);
        let (xml, created_assets) =
            match stage_xml_assets(&xml, &export.assets, &export.asset_names, id, library_root) {
                Ok(staged) => staged,
                Err(e) => {
                    failed.push((title, e));
                    continue;
                }
            };
        let cleanup_assets = || {
            for path in &created_assets {
                let _ = std::fs::remove_file(path);
            }
        };
        let xml_path = temp_xml_path(id);
        if let Some(parent) = xml_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Err(e) = std::fs::write(&xml_path, xml.as_bytes()) {
            cleanup_assets();
            failed.push((title, crate::i18n::tf("写入临时 XML 失败：{e}", &[("e", format!("{}", e))])));
            continue;
        }
        let import = quiet_cli::import_docxml(bin, cli_library, &xml_path, target_in, false);
        let _ = std::fs::remove_file(&xml_path);
        let doc = match import {
            Ok(doc) => doc,
            Err(e) => {
                cleanup_assets();
                failed.push((title, e));
                continue;
            }
        };
        ok += 1;
        last_ok = Some(doc.clone());

        // 导出成功即自动建立双向关联；已随导出推过的批注记为已同步，避免下次误重推。
        // 用 `--library` 时路径是库内相对路径，库名取库根目录名；否则取目标首段。
        let library_name = if cli_library.is_some() {
            library_root
                .and_then(|root| root.file_name())
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_default()
        } else {
            target_in
                .split('/')
                .next()
                .filter(|name| !name.is_empty())
                .unwrap_or(target_in)
                .to_string()
        };
        let rev = quiet_cli::info(bin, cli_library, &doc)
            .map(|info| info.rev)
            .unwrap_or_default();
        // 导出成功即建立双向关联；synced_note_ids 先留空，只有批注真正导出/汇总成功后才记入。
        let annotated_ids: Vec<String> = item
            .highlights
            .iter()
            .filter(|hl| !hl.note.trim().is_empty() && !hl.quote.trim().is_empty())
            .map(|hl| hl.id.clone())
            .collect();
        let excluded_note_ids: Vec<String> = if include_highlights {
            Vec::new()
        } else {
            annotated_ids
        };
        if let Err(e) = backend.quiet_link(
            id,
            QuietDoc {
                library: library_name,
                library_path: library_root
                    .map(|root| root.to_string_lossy().to_string())
                    .unwrap_or_default(),
                path: doc.clone(),
                last_rev: rev.clone(),
                last_synced_at: now_unix_ms(),
                synced_note_ids: Vec::new(),
                pending: Vec::new(),
                pending_remote_rev: String::new(),
                comment_ids: std::collections::BTreeMap::new(),
                excluded_note_ids,
            },
        ) {
            failed.push((title, crate::i18n::tf("保存 Quiet 关联状态失败：{}", &[("0", format!("{}", err(e)))])));
            ok = ok.saturating_sub(1);
            continue;
        }

        if include_highlights && !item.highlights.is_empty() {
            let outcome = attach_quiet_comments(
                bin,
                cli_library,
                &doc,
                &item.highlights,
                &export.unplaced,
                &export.blocks,
            );
            let comment_links = outcome.links;
            let mut synced_ids: Vec<String> =
                comment_links.iter().map(|(hid, _)| hid.clone()).collect();
            let mut fallback: Vec<usize> = outcome.failed;
            for ix in export.unplaced {
                if !fallback.contains(&ix) {
                    fallback.push(ix);
                }
            }
            if !fallback.is_empty() {
                let summary = annotation_summary(&item.highlights, &fallback);
                if !summary.trim().is_empty() {
                    let anchor = match quiet_cli::list_blocks(bin, &doc, cli_library) {
                        Ok(blocks) => summary_anchor(&blocks, &title),
                        Err(e) => {
                            crate::logging::line(
                                "WARN",
                                &format!("quiet summary anchor failed: {e}"),
                            );
                            None
                        }
                    };
                    if let Err(e) = quiet_cli::insert_summary(
                        bin,
                        cli_library,
                        &doc,
                        anchor.as_deref(),
                        &summary,
                    ) {
                        // 汇总没写进 Quiet：只记已内联成功的 synced_ids，失败批注落进待推队列绝不污染。
                        let queued: Vec<QuietPendingComment> = fallback
                            .iter()
                            .filter_map(|ix| item.highlights.get(*ix))
                            .filter(|hl| {
                                !hl.note.trim().is_empty() && !hl.quote.trim().is_empty()
                            })
                            .map(|hl| QuietPendingComment {
                                highlight_id: hl.id.clone(),
                                quote: hl.quote.clone(),
                                note: hl.note.clone(),
                                created_at: hl.created_at,
                                op: crate::api::QuietNoteOp::Add,
                                comment_id: String::new(),
                            })
                            .collect();
                        let final_rev = quiet_cli::info(bin, cli_library, &doc)
                            .ok()
                            .map(|info| info.rev)
                            .filter(|r| !r.is_empty() && r != &rev);
                        let mut detail = crate::i18n::tf("批注兜底写入失败：{e}", &[("e", format!("{}", e))]);
                        if !queued.is_empty()
                            || !comment_links.is_empty()
                            || !synced_ids.is_empty()
                            || final_rev.is_some()
                        {
                            if let Err(pe) = backend.quiet_note_result(
                                id,
                                crate::api::QuietNoteReport {
                                    synced_ids,
                                    comment_links,
                                    pending: queued,
                                    new_rev: final_rev,
                                    ..Default::default()
                                },
                            ) {
                                detail.push_str(&crate::i18n::tf("；且回写待推队列失败：{}", &[("0", format!("{}", err(pe)))]));
                            }
                        }
                        failed.push((title, detail));
                        ok = ok.saturating_sub(1);
                        continue;
                    }
                    for ix in &fallback {
                        if let Some(hl) = item.highlights.get(*ix) {
                            if !hl.note.trim().is_empty()
                                && !hl.quote.trim().is_empty()
                                && !synced_ids.contains(&hl.id)
                            {
                                synced_ids.push(hl.id.clone());
                            }
                        }
                    }
                }
            }
            // P0：批注落进 Quiet 会推进文档 rev，一次回写最终 rev、已同步 ID 与线程映射。
            let new_rev = quiet_cli::info(bin, cli_library, &doc)
                .ok()
                .map(|info| info.rev)
                .filter(|r| !r.is_empty() && r != &rev);
            if !synced_ids.is_empty() || !comment_links.is_empty() || new_rev.is_some() {
                if let Err(e) = backend.quiet_note_result(
                    id,
                    crate::api::QuietNoteReport {
                        synced_ids,
                        comment_links,
                        new_rev,
                        ..Default::default()
                    },
                ) {
                    failed.push((title, crate::i18n::tf("回写 Quiet 批注状态失败：{}", &[("0", format!("{}", err(e)))])));
                    ok = ok.saturating_sub(1);
                    continue;
                }
            }
        }
    }
    // 批注与兜底都写完之后再打开，避免把半成品页面推到前台。
    if open_after {
        if let Some(path) = last_ok.as_deref() {
            let _ = quiet_cli::open_doc(bin, path, cli_library);
        }
    }
    summarize_quiet_import(ok, skipped_linked, &failed, target_in, multi, last_ok.as_deref())
}

/// 把 `<title>` 换成用户在导出弹窗里确认的标题。
#[cfg(not(target_family = "wasm"))]
#[doc(hidden)]
pub fn replace_xml_title(xml: &str, title: &str) -> String {
    if let (Some(start), Some(end)) = (xml.find("<title>"), xml.find("</title>")) {
        if start < end {
            let mut out = String::new();
            out.push_str(&xml[..start]);
            out.push_str("<title>");
            out.push_str(&xml_escape(title));
            out.push_str("</title>");
            out.push_str(&xml[end + "</title>".len()..]);
            return out;
        }
    }
    xml.to_string()
}

#[cfg(not(target_family = "wasm"))]
fn xml_escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

/// 把本地图片复制进 Quiet 库的 `.assets/`，并把 XML 里的 `.assets/<name>` 换成唯一名。
/// 返回实际写入的路径，调用方在导入失败时据此回滚。
#[cfg(not(target_family = "wasm"))]
#[doc(hidden)]
pub fn stage_xml_assets(
    xml: &str,
    assets: &[std::path::PathBuf],
    asset_names: &[String],
    id: &str,
    library_root: Option<&std::path::Path>,
) -> std::result::Result<(String, Vec<std::path::PathBuf>), String> {
    let referenced: Vec<(usize, std::path::PathBuf, String)> = assets
        .iter()
        .enumerate()
        .filter_map(|(seq, path)| {
            let name = asset_names
                .get(seq)
                .cloned()
                .or_else(|| path.file_name().and_then(|n| n.to_str()).map(str::to_string))?;
            let needle = format!("src=\".assets/{}\"", xml_escape(&name));
            xml.contains(&needle).then_some((seq, path.clone(), name))
        })
        .collect();
    if referenced.is_empty() {
        return Ok((xml.to_string(), Vec::new()));
    }
    let Some(root) = library_root else {
        return Err(crate::i18n::t("导出包含本地资源，但未找到目标 Quiet 库路径").to_string());
    };
    let assets_dir = root.join(".assets");
    std::fs::create_dir_all(&assets_dir)
        .map_err(|e| crate::i18n::tf("创建 Quiet 资产目录失败：{e}", &[("e", format!("{}", e))]))?;
    let stamp = web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let short_id: String = id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(8)
        .collect();
    let run = ASSET_SEQ.fetch_add(1, Ordering::Relaxed);
    let mut out = xml.to_string();
    let mut created: Vec<std::path::PathBuf> = Vec::new();
    for (seq, path, name) in referenced {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let convert = quiet_cli::needs_png_conversion(&path);
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("img")
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') { c } else { '_' })
            .take(40)
            .collect::<String>();
        let stem = if stem.trim_matches('_').is_empty() { "img" } else { stem.trim_matches('_') };
        let suffix = if convert { "png".to_string() } else { ext.clone() };
        let unique = format!("ff-{short_id}-{run}-{stamp}-{seq}-{stem}.{suffix}");
        let dest = assets_dir.join(&unique);
        let written = if convert {
            quiet_cli::transcode_to_png_named(&path, &dest)
        } else {
            std::fs::copy(&path, &dest).is_ok()
        };
        if !written {
            for path in &created {
                let _ = std::fs::remove_file(path);
            }
            return Err(crate::i18n::tf("复制图片资产失败：{}", &[("0", format!("{}", path.display()))]));
        }
        created.push(dest);
        out = out.replace(
            &format!("src=\".assets/{}\"", xml_escape(&name)),
            &format!("src=\".assets/{}\"", xml_escape(&unique)),
        );
    }
    Ok((out, created))
}

#[cfg(not(target_family = "wasm"))]
fn temp_xml_path(id: &str) -> std::path::PathBuf {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    std::hash::Hash::hash(id, &mut hasher);
    std::env::temp_dir().join(format!(
        "fullfold-quiet-{}-{:016x}.xml",
        std::process::id(),
        std::hash::Hasher::finish(&hasher)
    ))
}

/// 把带文字的批注挂到 Quiet 原生评论；返回挂不上的下标与成功的线程映射。
#[cfg(not(target_family = "wasm"))]
struct CommentOutcome {
    failed: Vec<usize>,
    links: Vec<(String, crate::api::QuietCommentSync)>,
}

/// 找到元信息块（作者/日期/标签/原文）的 ref，兜底汇总插在它后面。
#[cfg(not(target_family = "wasm"))]
fn summary_anchor(blocks: &[quiet_cli::QuietBlock], title: &str) -> Option<String> {
    let meta_root = blocks
        .iter()
        .find(|block| {
            let text = block.text.trim_start();
            text.starts_with(crate::i18n::t("作者："))
                || text.starts_with(crate::i18n::t("日期："))
                || text.starts_with(crate::i18n::t("剪藏："))
                || text.starts_with(crate::i18n::t("标签："))
                || text.contains(crate::i18n::t("原文：http"))
        })
        .map(|block| block.root.clone());
    // 插在元信息引用块之后、备注/正文之前，不抢标题层级。
    if let Some(root) = meta_root {
        return blocks
            .iter()
            .find(|block| {
                block.depth == 0
                    && block.root != root
                    && !block.text.trim().is_empty()
            })
            .map(|block| block.reference.clone());
    }
    // 没有元信息：插在标题后的第一个正文块之前。
    blocks
        .iter()
        .find(|block| {
            block.depth == 0
                && !block.text.trim().is_empty()
                && block.text.trim() != title.trim()
        })
        .map(|block| block.reference.clone())
}

#[cfg(not(target_family = "wasm"))]
fn attach_quiet_comments(
    bin: &std::path::Path,
    library: Option<&std::path::Path>,
    doc: &str,
    highlights: &[crate::api::Highlight],
    unplaced: &[usize],
    blocks: &[QuietXmlBlock],
) -> CommentOutcome {
    let annotated = |i: usize| {
        highlights
            .get(i)
            .is_some_and(|hl| !hl.note.trim().is_empty() && !hl.quote.trim().is_empty())
    };
    let cli_blocks = match quiet_cli::list_blocks(bin, doc, library) {
        Ok(blocks) => blocks,
        Err(_) => {
            return CommentOutcome {
                failed: (0..highlights.len())
                    .filter(|i| annotated(*i) && !unplaced.contains(i))
                    .collect(),
                links: Vec::new(),
            };
        }
    };

    let refs = notes::map_xml_blocks_to_cli_refs(blocks, &cli_blocks);
    let mut failed: Vec<usize> = Vec::new();
    let mut links: Vec<(String, crate::api::QuietCommentSync)> = Vec::new();
    let mut unsupported = false;
    let mut order: Vec<usize> = (0..highlights.len()).collect();
    order.sort_by_key(|i| (highlights[*i].start, highlights[*i].end));
    for ix in order {
        if unplaced.contains(&ix) {
            continue;
        }
        let hl = &highlights[ix];
        let note = hl.note.trim();
        if note.is_empty() || hl.quote.trim().is_empty() {
            continue;
        }
        if unsupported {
            failed.push(ix);
            continue;
        }
        let quote = hl.quote.trim();
        let notes::XmlAnchor::Found {
            reference,
            occurrence,
        } = notes::resolve_xml_anchor(blocks, &refs, hl, quote)
        else {
            failed.push(ix);
            continue;
        };
        match quiet_cli::add_comment(
            bin,
            library,
            doc,
            &reference,
            note,
            quote,
            occurrence,
            "Fullfold",
        ) {
            Ok(added) => {
                links.push((
                    hl.id.clone(),
                    crate::api::QuietCommentSync {
                        comment_id: added.comment_id,
                        reply_id: added.reply_id,
                        note: note.to_string(),
                    },
                ));
            }
            Err(e) => {
                // CLI 明确说明该目标是引用块根：仅对这一条换不带 --quote 重试，
                // 绝不把它误判成旧版 CLI 而影响文档内其他普通段落。
                if quiet_cli::quote_block_rejects_inline_quote(&e) {
                    if let Ok(added) = quiet_cli::add_block_comment(
                        bin,
                        library,
                        doc,
                        &reference,
                        note,
                        "Fullfold",
                    ) {
                        links.push((
                            hl.id.clone(),
                            crate::api::QuietCommentSync {
                                comment_id: added.comment_id,
                                reply_id: added.reply_id,
                                note: note.to_string(),
                            },
                        ));
                        continue;
                    }
                }
                failed.push(ix);
                if quiet_cli::comment_unsupported(&e) {
                    unsupported = true;
                }
            }
        }
    }
    CommentOutcome { failed, links }
}

/// 兜底汇总（仅未原位落上/挂上的条目）：没有标题，插在元信息后，不抢大纲层级。
#[cfg(not(target_family = "wasm"))]
fn annotation_summary(highlights: &[crate::api::Highlight], failed: &[usize]) -> String {
    let mut body = String::new();
    let mut indexes = failed.to_vec();
    indexes.sort_unstable();
    indexes.dedup();
    for ix in indexes {
        let Some(hl) = highlights.get(ix) else {
            continue;
        };
        let quote = crate::api::quiet_sanitize_annotation(&hl.quote);
        let quote = quote.split_whitespace().collect::<Vec<_>>().join(" ");
        let note = crate::api::quiet_sanitize_annotation(&hl.note);
        let note = note.split_whitespace().collect::<Vec<_>>().join(" ");
        if quote.is_empty() && note.is_empty() {
            continue;
        }
        if !quote.is_empty() {
            body.push_str(&format!("> {}\n\n", crate::api::quiet_defuse_callout(&quote)));
        }
        if !note.is_empty() {
            body.push_str(&crate::i18n::tf("批注：{note}\n\n", &[("note", format!("{}", note))]));
        }
    }
    if body.is_empty() {
        return String::new();
    }
    crate::i18n::tf("**划词高亮与批注（未能原位标注）**\n\n{body}---\n", &[("body", format!("{}", body))])
}

/// 批量导出结果：部分失败绝不静默当成功，必须给出成功数与首条失败明细。
#[cfg(not(target_family = "wasm"))]
#[doc(hidden)]
pub fn summarize_quiet_import(
    ok: usize,
    skipped: usize,
    failed: &[(String, String)],
    target_in: &str,
    multi: bool,
    last_ok: Option<&str>,
) -> std::result::Result<String, String> {
    let failed_count = failed.len();
    if ok == 0 {
        if failed.is_empty() && skipped > 0 {
            return Ok(crate::i18n::tf("所选 {skipped} 篇已在 Quiet 中，未重复创建", &[("skipped", format!("{}", skipped))]));
        }
        let detail = failed
            .first()
            .map(|(title, e)| format!("「{title}」：{e}"))
            .unwrap_or_else(|| crate::i18n::t("导出失败").into());
        return Err(detail);
    }
    let skipped_note = if skipped > 0 {
        crate::i18n::tf("，跳过 {skipped} 篇已关联", &[("skipped", format!("{}", skipped))])
    } else {
        String::new()
    };
    if failed_count > 0 {
        let (first_title, first_err) = &failed[0];
        return Err(crate::i18n::tf("已导出 {ok} 篇{skipped_note}，{failed_count} 篇失败（首条「{first_title}」：{first_err}）", &[("ok", format!("{}", ok)), ("skipped_note", format!("{}", skipped_note)), ("failed_count", format!("{}", failed_count)), ("first_title", format!("{}", first_title)), ("first_err", format!("{}", first_err))]));
    }
    if multi {
        Ok(crate::i18n::tf("已导出 {ok} 篇富文本文档到 Quiet：{target_in}{skipped_note}", &[("ok", format!("{}", ok)), ("target_in", format!("{}", target_in)), ("skipped_note", format!("{}", skipped_note))]))
    } else {
        Ok(crate::i18n::tf("已导出到 Quiet：{}{skipped_note}", &[("0", format!("{}", last_ok.unwrap_or_default())), ("skipped_note", format!("{}", skipped_note))]))
    }
}

/// 关联文档的 CLI 寻址：只要知道库根，就始终传 `--library <库根>` 并把路径
/// 折算成库内相对路径。绝不在有库根时丢弃 `--library`（同名库会 `ambiguous`），
/// 也不把子目录名误当成库名。
///
/// 纯路径推导，网页演示与桌面端共用（网页不跑 Quiet CLI，但界面共用同一套
/// 文档关联状态）。
pub(crate) fn quiet_doc_cli_args(doc: &QuietDoc) -> (Option<PathBuf>, String) {
    if doc.library_path.is_empty() {
        return (None, doc.path.clone());
    }
    let prefix = format!("{}/", doc.library);
    let rel = if !doc.library.is_empty() && doc.path.starts_with(&prefix) {
        doc.path[prefix.len()..].to_string()
    } else {
        doc.path.clone()
    };
    (Some(PathBuf::from(&doc.library_path)), rel)
}

/// 重新关联时挑选库根：优先沿用已保存的库根，其次按库名唯一匹配；
/// 同名多库且保存的根不在其中时返回候选列表，交给界面让用户确认。
///
/// 纯匹配逻辑，无平台依赖。
pub fn resolve_relink_library_root(
    libraries: &[crate::quiet_cli::QuietLibrary],
    library_name: &str,
    preferred_root: Option<&str>,
) -> std::result::Result<Option<String>, Vec<crate::quiet_cli::QuietLibrary>> {
    let mut matches: Vec<&crate::quiet_cli::QuietLibrary> = libraries
        .iter()
        .filter(|lib| lib.name == library_name && !lib.path.is_empty() && lib.available)
        .collect();
    if matches.is_empty() {
        matches = libraries
            .iter()
            .filter(|lib| lib.name == library_name && !lib.path.is_empty())
            .collect();
    }
    if let Some(root) = preferred_root.map(str::trim).filter(|s| !s.is_empty()) {
        if matches.iter().any(|lib| lib.path == root) {
            return Ok(Some(root.to_string()));
        }
    }
    match matches.len() {
        0 => Ok(preferred_root
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)),
        1 => Ok(Some(matches[0].path.clone())),
        _ => Err(matches.into_iter().cloned().collect()),
    }
}

#[cfg(not(target_family = "wasm"))]
fn now_unix_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(not(target_family = "wasm"))]
mod notes;
/// 集成测试辅助：核对关联文档的 CLI 寻址（库根 + 库内相对路径）。
#[doc(hidden)]
pub fn quiet_doc_cli_args_for_test(doc: &QuietDoc) -> (Option<std::path::PathBuf>, String) {
    quiet_doc_cli_args(doc)
}
#[cfg(not(target_family = "wasm"))]
pub(super) use notes::{
    quiet_apply_remote, quiet_push_notes, quiet_restore_version, quiet_sync_doc, quiet_sync_scan,
};
#[cfg(not(target_family = "wasm"))]
pub use notes::{
    quiet_apply_remote_with_bin, quiet_push_notes_with_bin, quiet_restore_version_with_bin,
    quiet_sync_doc_collect_for_test, quiet_sync_scan_collect_for_test, version_body_for_test,
};
#[cfg(not(target_family = "wasm"))]
pub use self::resolve_relink_library_root as resolve_relink_library_root_for_test;
