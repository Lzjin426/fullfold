//! Quiet.md XML 导出与双向同步逻辑（从 `bg` 拆出，专注批注锚定、资产暂存与版本扫描）。

#[cfg(not(target_family = "wasm"))]
use std::path::PathBuf;
#[cfg(not(target_family = "wasm"))]
use std::sync::atomic::{AtomicUsize, Ordering};
#[cfg(not(target_family = "wasm"))]
use std::sync::Mutex;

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
) -> std::result::Result<String, String> {
    let multi = ids.len() > 1;
    let mut failed: Vec<(String, String)> = Vec::new();
    let mut ok = 0usize;
    let mut skipped_linked = 0usize;
    let mut last_ok: Option<String> = None;
    for id in ids {
        let item = match backend.item(id) {
            Ok(item) => item,
            Err(e) => {
                failed.push((id.clone(), err(e)));
                continue;
            }
        };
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
            // 图片条目没有正文 XML：沿用 Markdown 导入。
            let result = backend
                .export_quiet_markdown(id, include_highlights)
                .map_err(err)
                .and_then(|exp| {
                    quiet_cli::export_rich_doc(bin, &title, &exp.markdown, target_in, false)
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

        let export = match backend.export_quiet_docxml(id, include_highlights) {
            Ok(export) => export,
            Err(e) => {
                failed.push((title, err(e)));
                continue;
            }
        };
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
            failed.push((title, format!("写入临时 XML 失败：{e}")));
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
        let library_name = target_in
            .split('/')
            .next()
            .filter(|name| !name.is_empty())
            .unwrap_or(target_in)
            .to_string();
        let rev = quiet_cli::info(bin, cli_library, &doc)
            .map(|info| info.rev)
            .unwrap_or_default();
        // 只有随本次导出真正推过批注（内联或汇总兜底）才记为已同步；
        // 未勾选「包含高亮」时批注没进 Quiet，不能预置成已同步。
        let synced_note_ids: Vec<String> = if include_highlights {
            item.highlights
                .iter()
                .filter(|hl| !hl.note.trim().is_empty() && !hl.quote.trim().is_empty())
                .map(|hl| hl.id.clone())
                .collect()
        } else {
            Vec::new()
        };
        let _ = backend.quiet_link(
            id,
            QuietDoc {
                library: library_name,
                library_path: library_root
                    .map(|root| root.to_string_lossy().to_string())
                    .unwrap_or_default(),
                path: doc.clone(),
                last_rev: rev,
                last_synced_at: now_unix_ms(),
                synced_note_ids,
                pending: Vec::new(),
            },
        );

        if include_highlights && !item.highlights.is_empty() {
            let outcome = attach_quiet_comments(
                bin,
                cli_library,
                &doc,
                &item.highlights,
                &export.unplaced,
                &export.blocks,
            );
            let mut fallback: Vec<usize> = outcome.failed;
            for ix in export.unplaced {
                if !fallback.contains(&ix) {
                    fallback.push(ix);
                }
            }
            if !fallback.is_empty() {
                let summary = annotation_summary(&item.highlights, &fallback);
                if !summary.trim().is_empty() {
                    let anchor = quiet_cli::list_blocks(bin, &doc, cli_library)
                        .ok()
                        .and_then(|blocks| summary_anchor(&blocks, &title));
                    if let Err(e) = quiet_cli::insert_summary(
                        bin,
                        cli_library,
                        &doc,
                        anchor.as_deref(),
                        &summary,
                    ) {
                        // 汇总没写进 Quiet：把这些批注落进待推队列，下次启动继续推，绝不丢。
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
                            })
                            .collect();
                        if !queued.is_empty() {
                            let _ = backend.quiet_note_result(id, &[], queued, None);
                        }
                        failed.push((title, format!("批注兜底写入失败：{e}")));
                        ok = ok.saturating_sub(1);
                        continue;
                    }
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
        return Err("导出包含本地资源，但未找到目标 Quiet 库路径".to_string());
    };
    let assets_dir = root.join(".assets");
    std::fs::create_dir_all(&assets_dir)
        .map_err(|e| format!("创建 Quiet 资产目录失败：{e}"))?;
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
            return Err(format!("复制图片资产失败：{}", path.display()));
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

/// 把带文字的批注挂到 Quiet 原生评论；返回挂不上的 highlights 下标。
#[cfg(not(target_family = "wasm"))]
struct CommentOutcome {
    failed: Vec<usize>,
}

#[cfg(not(target_family = "wasm"))]
fn normalized_block_text(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// 找到元信息块（作者/日期/标签/原文）的 ref，兜底汇总插在它后面。
#[cfg(not(target_family = "wasm"))]
fn summary_anchor(blocks: &[quiet_cli::QuietBlock], title: &str) -> Option<String> {
    let meta_root = blocks
        .iter()
        .find(|block| {
            let text = block.text.trim_start();
            text.starts_with("作者：")
                || text.starts_with("日期：")
                || text.starts_with("剪藏：")
                || text.starts_with("标签：")
                || text.contains("原文：http")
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
fn block_occurrence(block: &QuietXmlBlock, hl: &crate::api::Highlight, quote: &str) -> usize {
    let total = block.text.matches(quote).count();
    if total <= 1 {
        return 1;
    }
    let rel = hl
        .start
        .saturating_sub(block.start)
        .min(block.source_text.len());
    let before = block.source_text.get(..rel).unwrap_or("");
    let count = before.matches(quote).count();
    let source_total = block.source_text.matches(quote).count();
    // 源码里 quote 的总次数与渲染文本一致时，count+1 对 0..total 全部精确。
    if source_total == total {
        return (count + 1).min(total);
    }
    // 源码被 Markdown 标记打断时按相对位置估算，仍保证落在块内第 1..=total 次。
    let span = block.end.saturating_sub(block.start).max(1);
    let ratio = (hl.start.saturating_sub(block.start) as f64 / span as f64).clamp(0.0, 0.999);
    ((ratio * total as f64).floor() as usize + 1).min(total)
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
            };
        }
    };

    // 生成块 → Quiet ref：按文档顺序做文本匹配，跳过标题/元信息/备注块。
    let mut refs: Vec<Option<String>> = vec![None; blocks.len()];
    let mut cursor = 0usize;
    for (bi, block) in blocks.iter().enumerate() {
        let want = normalized_block_text(&block.text);
        if want.is_empty() {
            continue;
        }
        let mut found = None;
        for (ci, cli) in cli_blocks.iter().enumerate().skip(cursor) {
            let got = normalized_block_text(&cli.text);
            let exact = got == want;
            // 非可批注块只认精确文本；可批注正文才允许长文本包含，短中文绝不靠 contains 拉飞游标。
            let contains = block.commentable
                && want.chars().count() >= 8
                && got.contains(&want);
            if exact || contains {
                found = Some(ci);
                break;
            }
        }
        if let Some(ci) = found {
            if block.commentable {
                refs[bi] = Some(cli_blocks[ci].reference.clone());
            }
            cursor = ci + 1;
        }
    }

    let mut failed: Vec<usize> = Vec::new();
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
        let mut candidates: Vec<usize> = blocks
            .iter()
            .enumerate()
            .filter(|(bi, block)| {
                block.commentable
                    && block.text.contains(quote)
                    && block.start <= hl.start
                    && hl.start < block.end
                    && refs[*bi].is_some()
            })
            .map(|(bi, _)| bi)
            .collect();
        if candidates.is_empty() {
            // hl.start 明确落在标题/表格/代码块等不可批注块（或跨块）时，宁可兜底，
            // 也不能全篇搜同词挂到无关正文段。
            let inside_known = blocks.iter().any(|block| {
                block.end > block.start && block.start <= hl.start && hl.start < block.end
            });
            if inside_known {
                failed.push(ix);
                continue;
            }
            candidates = blocks
                .iter()
                .enumerate()
                .filter(|(_, block)| block.commentable && block.text.contains(quote))
                .map(|(bi, _)| bi)
                .filter(|bi| refs[*bi].is_some())
                .collect();
        }
        // 嵌套块取最小范围（列表项里的段落等）。
        candidates.sort_by_key(|bi| {
            let b = &blocks[*bi];
            (b.end.saturating_sub(b.start), b.start)
        });
        let Some(&bi) = candidates.first() else {
            failed.push(ix);
            continue;
        };
        let Some(reference) = refs[bi].clone() else {
            failed.push(ix);
            continue;
        };
        let occurrence = block_occurrence(&blocks[bi], hl, quote);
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
            Ok(_rev) => {}
            Err(e) => {
                // CLI 明确说明该目标是引用块根：仅对这一条换不带 --quote 重试，
                // 绝不把它误判成旧版 CLI 而影响文档内其他普通段落。
                if quiet_cli::quote_block_rejects_inline_quote(&e) {
                    if quiet_cli::add_block_comment(
                        bin,
                        library,
                        doc,
                        &reference,
                        note,
                        "Fullfold",
                    )
                    .is_ok()
                    {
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
    CommentOutcome { failed }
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
            body.push_str(&format!("批注：{note}\n\n"));
        }
    }
    if body.is_empty() {
        return String::new();
    }
    format!("**划词高亮与批注（未能原位标注）**\n\n{body}---\n")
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
            return Ok(format!("所选 {skipped} 篇已在 Quiet 中，未重复创建"));
        }
        let detail = failed
            .first()
            .map(|(title, e)| format!("「{title}」：{e}"))
            .unwrap_or_else(|| "导出失败".into());
        return Err(detail);
    }
    let skipped_note = if skipped > 0 {
        format!("，跳过 {skipped} 篇已关联")
    } else {
        String::new()
    };
    if failed_count > 0 {
        let (first_title, first_err) = &failed[0];
        return Err(format!(
            "已导出 {ok} 篇{skipped_note}，{failed_count} 篇失败（首条「{first_title}」：{first_err}）"
        ));
    }
    if multi {
        Ok(format!(
            "已导出 {ok} 篇富文本文档到 Quiet：{target_in}{skipped_note}"
        ))
    } else {
        Ok(format!(
            "已导出到 Quiet：{}{skipped_note}",
            last_ok.unwrap_or_default()
        ))
    }
}

fn now_unix_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// 关联文档的 CLI 寻址：路径自带库名前缀时走全局寻址；
/// 隔离测试里路径不带前缀时退回 `--library <库根>`。
pub(crate) fn quiet_doc_cli_args(doc: &QuietDoc) -> (Option<PathBuf>, String) {
    let prefix = format!("{}/", doc.library);
    if doc.library.is_empty() || doc.path.starts_with(&prefix) {
        (None, doc.path.clone())
    } else if !doc.library_path.is_empty() {
        (Some(PathBuf::from(&doc.library_path)), doc.path.clone())
    } else {
        (None, doc.path.clone())
    }
}

/// 版本快照：Quiet 当前正文 + 带回时间与 rev 头的批注清单。
fn compose_quiet_snapshot(markdown: &str, comments: &[quiet_cli::QuietComment]) -> String {
    let mut out = markdown.to_string();
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str("\n---\n\n");
    if comments.is_empty() {
        out.push_str("## Quiet 批注（0）\n");
        return out;
    }
    out.push_str(&format!("## Quiet 批注（{}）\n\n", comments.len()));
    for (index, comment) in comments.iter().enumerate() {
        let quote = comment
            .quote
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let author = if comment.author.trim().is_empty() {
            "匿名"
        } else {
            comment.author.trim()
        };
        out.push_str(&format!(
            "{}. **{}** · {} · {}\n",
            index + 1,
            author,
            comment.at,
            comment.status
        ));
        if !quote.is_empty() {
            out.push_str(&format!("   > {quote}\n"));
        }
        for reply in &comment.replies {
            let text = reply.text.split_whitespace().collect::<Vec<_>>().join(" ");
            let author = if reply.author.trim().is_empty() {
                "匿名"
            } else {
                reply.author.trim()
            };
            out.push_str(&format!("   - {author}：{text}\n"));
        }
        out.push('\n');
    }
    out
}

/// 锚不上正文时的兜底汇总（追加到文末，不抢正文标题层级）。
fn quiet_summary_markdown(comments: &[QuietPendingComment]) -> String {
    let mut body = String::new();
    for comment in comments {
        let quote = crate::api::quiet_sanitize_annotation(&comment.quote);
        let quote = quote.split_whitespace().collect::<Vec<_>>().join(" ");
        let note = crate::api::quiet_sanitize_annotation(&comment.note);
        let note = note.split_whitespace().collect::<Vec<_>>().join(" ");
        if quote.is_empty() && note.is_empty() {
            continue;
        }
        if !quote.is_empty() {
            body.push_str(&format!(
                "> {}\n\n",
                crate::api::quiet_defuse_callout(&quote)
            ));
        }
        if !note.is_empty() {
            body.push_str(&format!("批注：{note}\n\n"));
        }
    }
    if body.is_empty() {
        return String::new();
    }
    format!("**批注汇总**\n\n{body}---\n")
}

struct PushOutcome {
    pushed: usize,
    remaining: usize,
    wrote: bool,
    error: Option<String>,
}

/// 把待推批注逐条推到 Quiet：正文块内锚定 → 引用块整块批注 → 文末汇总兜底，绝不丢。
fn push_pending_quiet_comments(
    backend: &SharedBackend,
    bin: &std::path::Path,
    id: &ItemId,
    doc: &QuietDoc,
    enqueue: Vec<QuietPendingComment>,
) -> PushOutcome {
    let _push_guard = QUIET_PUSH_LOCK
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    // 抢到锁后重读最新队列：并发的另一笔推送可能已经推完同一批，避免重复评论。
    let doc = backend
        .item(id)
        .ok()
        .and_then(|item| item.quiet_doc)
        .unwrap_or_else(|| doc.clone());
    let doc = &doc;
    let mut queue: Vec<QuietPendingComment> = doc.pending.clone();
    for comment in enqueue {
        if doc.synced_note_ids.contains(&comment.highlight_id) {
            continue;
        }
        if !queue
            .iter()
            .any(|pending| pending.highlight_id == comment.highlight_id)
        {
            queue.push(comment);
        }
    }
    if queue.is_empty() {
        return PushOutcome {
            pushed: 0,
            remaining: 0,
            wrote: false,
            error: None,
        };
    }
    // 先落盘再调 CLI：进程中途退出也不丢待推批注。
    let persisted = backend
        .quiet_note_result(id, &[], queue.clone(), None)
        .is_ok();
    let (library, path) = quiet_doc_cli_args(doc);
    let library = library.as_deref();
    let blocks = match quiet_cli::list_blocks(bin, &path, library) {
        Ok(blocks) => blocks,
        Err(e) => {
            return PushOutcome {
                pushed: 0,
                remaining: queue.len(),
                wrote: persisted,
                error: Some(e),
            };
        }
    };
    let mut remaining: Vec<QuietPendingComment> = Vec::new();
    let mut fallback: Vec<QuietPendingComment> = Vec::new();
    let mut synced: Vec<String> = Vec::new();
    let mut new_rev: Option<String> = None;
    let mut unsupported = false;
    for comment in queue {
        let quote = comment.quote.trim().to_string();
        let note = comment.note.trim().to_string();
        if quote.is_empty() || note.is_empty() {
            // 空引文/空批注无法推送；标记已处理，避免下次启动反复重试。
            synced.push(comment.highlight_id.clone());
            continue;
        }
        if unsupported {
            fallback.push(comment);
            continue;
        }
        let mut candidates: Vec<&quiet_cli::QuietBlock> = blocks
            .iter()
            .filter(|block| !block.is_quote_root && block.text.contains(&quote))
            .collect();
        candidates.sort_by_key(|block| block.text.chars().count());
        let Some(block) = candidates.first() else {
            fallback.push(comment);
            continue;
        };
        let occurrence = 1;
        match quiet_cli::add_comment(
            bin,
            library,
            &path,
            &block.reference,
            &note,
            &quote,
            occurrence,
            "Fullfold",
        ) {
            Ok(rev) => {
                synced.push(comment.highlight_id.clone());
                if !rev.is_empty() {
                    new_rev = Some(rev);
                }
            }
            Err(e) => {
                if quiet_cli::quote_block_rejects_inline_quote(&e) {
                    match quiet_cli::add_block_comment(
                        bin,
                        library,
                        &path,
                        &block.reference,
                        &note,
                        "Fullfold",
                    ) {
                        Ok(rev) => {
                            synced.push(comment.highlight_id.clone());
                            if !rev.is_empty() {
                                new_rev = Some(rev);
                            }
                        }
                        Err(_) => fallback.push(comment),
                    }
                } else if quiet_cli::comment_unsupported(&e) {
                    unsupported = true;
                    fallback.push(comment);
                } else {
                    remaining.push(comment);
                }
            }
        }
    }
    let mut error: Option<String> = None;
    if !fallback.is_empty() {
        let summary = quiet_summary_markdown(&fallback);
        if summary.trim().is_empty() {
            for comment in fallback {
                synced.push(comment.highlight_id);
            }
        } else {
            match quiet_cli::insert_summary(bin, library, &path, None, &summary) {
                Ok(rev) => {
                    for comment in fallback {
                        synced.push(comment.highlight_id);
                    }
                    if !rev.is_empty() {
                        new_rev = Some(rev);
                    }
                }
                Err(e) => {
                    error = Some(format!("批注汇总写入失败：{e}"));
                    remaining.extend(fallback);
                }
            }
        }
    }
    let pushed = synced.len();
    let wrote = backend
        .quiet_note_result(id, &synced, remaining.clone(), new_rev)
        .is_ok()
        || persisted;
    PushOutcome {
        pushed,
        remaining: remaining.len(),
        wrote,
        error,
    }
}

/// 实时推送入口：先读最新条目（含待推队列），再推。
pub(super) fn quiet_push_notes(
    backend: &SharedBackend,
    id: &ItemId,
    enqueue: Vec<QuietPendingComment>,
) -> (Option<Item>, usize, usize, Option<String>) {
    let Some(bin) = quiet_cli::find_quiet_bin() else {
        // CLI 不在：新批注也必须先落盘进待推队列，绝不因启动环境而丢。
        let pending = persist_enqueue(backend, id, &enqueue).unwrap_or(enqueue.len());
        return (None, 0, pending, Some("未检测到 quiet 命令行".into()));
    };
    quiet_push_notes_with_bin(backend, &bin, id, enqueue)
}

/// 把新批注并入条目落盘的待推队列；返回合并后的队列长度。
fn persist_enqueue(
    backend: &SharedBackend,
    id: &ItemId,
    enqueue: &[QuietPendingComment],
) -> Option<usize> {
    let doc = backend.item(id).ok()?.quiet_doc?;
    let mut queue = doc.pending.clone();
    for comment in enqueue {
        if doc.synced_note_ids.contains(&comment.highlight_id)
            || queue
                .iter()
                .any(|pending| pending.highlight_id == comment.highlight_id)
        {
            continue;
        }
        queue.push(comment.clone());
    }
    backend
        .quiet_note_result(id, &[], queue.clone(), None)
        .ok()?;
    Some(queue.len())
}

#[doc(hidden)]
pub fn quiet_push_notes_with_bin(
    backend: &SharedBackend,
    bin: &std::path::Path,
    id: &ItemId,
    enqueue: Vec<QuietPendingComment>,
) -> (Option<Item>, usize, usize, Option<String>) {
    let Ok(item) = backend.item(id) else {
        return (None, 0, enqueue.len(), Some("条目读取失败".into()));
    };
    let Some(doc) = item.quiet_doc.clone() else {
        return (Some(item), 0, 0, None);
    };
    let outcome = push_pending_quiet_comments(backend, bin, id, &doc, enqueue);
    let refreshed = if outcome.wrote {
        backend.item(id).ok()
    } else {
        None
    };
    (refreshed, outcome.pushed, outcome.remaining, outcome.error)
}

/// 启动扫描：逐个串行检查已关联文档；变化存版本，顺带重试待推批注。
pub(super) fn quiet_sync_scan(backend: &SharedBackend, tx: &MsgSink) {
    let Some(bin) = quiet_cli::find_quiet_bin() else {
        let _ = tx.send(Msg::QuietScanDone {
            error: Some("未检测到 quiet 命令行".into()),
        });
        return;
    };
    quiet_sync_scan_with_bin(backend, tx, &bin);
}

fn quiet_sync_scan_with_bin(backend: &SharedBackend, tx: &MsgSink, bin: &std::path::Path) {
    let linked = match backend.quiet_linked() {
        Ok(linked) => linked,
        Err(e) => {
            let _ = tx.send(Msg::QuietScanDone {
                error: Some(err(e)),
            });
            return;
        }
    };
    for entry in linked {
        let (library, path) = quiet_doc_cli_args(&entry.doc);
        let library = library.as_deref();
        let mut lost = false;
        let mut version = None;
        let mut changed = false;
        match quiet_cli::info(bin, library, &path) {
            Ok(info) => {
                if info.rev != entry.doc.last_rev {
                    if let Ok(markdown) = quiet_cli::read_markdown(bin, library, &path) {
                        let comments =
                            quiet_cli::list_comments(bin, library, &path).unwrap_or_default();
                        let content = compose_quiet_snapshot(&markdown, &comments);
                        if let Ok(saved) = backend.quiet_save_version(
                            &entry.id,
                            &info.rev,
                            &entry.doc.path,
                            now_unix_ms(),
                            &content,
                        ) {
                            version = Some(saved);
                            changed = true;
                        }
                    }
                }
            }
            Err(e) => {
                if quiet_cli::classify_error(&e) == quiet_cli::QuietErrorKind::DocMissing {
                    lost = true;
                }
            }
        }
        let mut pushed = 0usize;
        let mut pending = entry.doc.pending.len();
        if !lost {
            // 推送前重读最新条目：快照落盘可能已改写指针，且要以最新队列为准。
            let fresh = backend.item(&entry.id).ok().and_then(|item| item.quiet_doc);
            if let Some(doc) = fresh.filter(|doc| !doc.pending.is_empty()) {
                let outcome = push_pending_quiet_comments(backend, bin, &entry.id, &doc, Vec::new());
                pushed = outcome.pushed;
                pending = outcome.remaining;
                changed |= outcome.wrote;
            }
        }
        let item = if changed { backend.item(&entry.id).ok() } else { None };
        if let Some(doc) = item.as_ref().and_then(|item| item.quiet_doc.as_ref()) {
            pending = doc.pending.len();
        }
        let _ = tx.send(Msg::QuietSyncItem {
            id: entry.id.clone(),
            lost,
            version,
            pushed,
            pending,
            item,
        });
    }
    let _ = tx.send(Msg::QuietScanDone { error: None });
}

/// 集成测试辅助：用指定 quiet 可执行文件跑一轮扫描并收集发出的全部 `Msg`。
#[doc(hidden)]
#[cfg(not(target_family = "wasm"))]
pub fn quiet_sync_scan_collect_for_test(
    backend: &SharedBackend,
    bin: &std::path::Path,
) -> Vec<Msg> {
    let (msg_tx, msg_rx) = async_channel::unbounded::<Msg>();
    let (wake_tx, _wake_rx) = async_channel::bounded::<()>(1);
    let sink = MsgSink {
        msgs: msg_tx,
        wake: wake_tx,
    };
    quiet_sync_scan_with_bin(backend, &sink, bin);
    let mut out = Vec::new();
    while let Ok(msg) = msg_rx.try_recv() {
        out.push(msg);
    }
    out
}
