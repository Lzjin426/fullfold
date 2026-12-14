//! Quiet comment push and version synchronization.

use super::*;
use push::push_pending_quiet_comments;

/// 关联文档的 CLI 寻址：只要知道库根，就始终传 `--library <库根>` 并把路径
/// 折算成库内相对路径。绝不在有库根时丢弃 `--library`（同名库会 `ambiguous`），
/// 也不把子目录名误当成库名。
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

/// 启动扫描：逐个串行检查已关联文档；变化存版本，顺带重试待推批注。
pub(in crate::bg) fn quiet_sync_scan(backend: &SharedBackend, tx: &MsgSink, sync_gen: u64) {
    let Some(bin) = quiet_cli::find_quiet_bin() else {
        let _ = tx.send(Msg::QuietScanDone {
            sync_gen,
            manual: false,
            error: Some("未找到 Quiet 连接组件".into()),
        });
        return;
    };
    quiet_sync_scan_with_bin(backend, tx, &bin, sync_gen);
}

fn quiet_sync_scan_with_bin(
    backend: &SharedBackend,
    tx: &MsgSink,
    bin: &std::path::Path,
    sync_gen: u64,
) {
    let linked = match backend.quiet_linked() {
        Ok(linked) => linked,
        Err(e) => {
            let _ = tx.send(Msg::QuietScanDone {
                sync_gen,
                manual: false,
                error: Some(err(e)),
            });
            return;
        }
    };
    for entry in linked {
        sync_linked_entry(backend, tx, bin, &entry, false, sync_gen, false);
    }
    let _ = tx.send(Msg::QuietScanDone {
        sync_gen,
        manual: false,
        error: None,
    });
}

/// 单篇轻量检查：窗口重新获得焦点时只核对当前关联文章，不做全库扫描。
/// `manual` 为 true（用户点「立即同步」）时还会刷新 `last_synced_at`，
/// 让「已是最新」也有可见反馈。
pub(in crate::bg) fn quiet_sync_doc(
    backend: &SharedBackend,
    tx: &MsgSink,
    id: &ItemId,
    manual: bool,
    sync_gen: u64,
) {
    let Some(bin) = quiet_cli::find_quiet_bin() else {
        let _ = tx.send(Msg::QuietScanDone {
            sync_gen,
            manual,
            error: Some("未找到 Quiet 连接组件".into()),
        });
        return;
    };
    quiet_sync_doc_with_bin(backend, tx, &bin, id, manual, sync_gen);
}

fn quiet_sync_doc_with_bin(
    backend: &SharedBackend,
    tx: &MsgSink,
    bin: &std::path::Path,
    id: &ItemId,
    manual: bool,
    sync_gen: u64,
) {
    let entry = match backend.item(id) {
        Ok(item) => match item.quiet_doc {
            Some(doc) => crate::api::QuietLinkedItem {
                id: item.id.clone(),
                title: item.title.clone(),
                doc,
            },
            None => {
                let _ = tx.send(Msg::QuietScanDone {
                    sync_gen,
                    manual,
                    error: None,
                });
                return;
            }
        },
        Err(e) => {
            let _ = tx.send(Msg::QuietScanDone {
                sync_gen,
                manual,
                error: Some(err(e)),
            });
            return;
        }
    };
    sync_linked_entry(backend, tx, bin, &entry, manual, sync_gen, manual);
    let _ = tx.send(Msg::QuietScanDone {
        sync_gen,
        manual,
        error: None,
    });
}

/// 应用 Quiet 侧的新改动：重新读取完整正文与 rev，再交给核心层写回 content.md。
pub(in crate::bg) fn quiet_apply_remote(
    backend: &SharedBackend,
    id: &ItemId,
) -> std::result::Result<crate::api::QuietApplyOutcome, String> {
    let bin = quiet_cli::find_quiet_bin().ok_or_else(|| "未找到 Quiet 连接组件".to_string())?;
    quiet_apply_remote_with_bin(backend, &bin, id)
}

/// 指定 CLI 的应用入口（集成测试与真实隔离库验证用）。
#[doc(hidden)]
pub fn quiet_apply_remote_with_bin(
    backend: &SharedBackend,
    bin: &std::path::Path,
    id: &ItemId,
) -> std::result::Result<crate::api::QuietApplyOutcome, String> {
    let item = backend.item(id).map_err(|e| e.to_string())?;
    let doc = item
        .quiet_doc
        .ok_or_else(|| "条目未关联 Quiet 文档".to_string())?;
    let (library, path) = quiet_doc_cli_args(&doc);
    let info = quiet_cli::info(bin, library.as_deref(), &path)
        .map_err(|e| format!("读取 Quiet 文档信息失败：{e}"))?;
    let markdown = quiet_cli::read_markdown(bin, library.as_deref(), &path)
        .map_err(|e| format!("读取 Quiet 正文失败：{e}"))?;
    let outcome = backend
        .quiet_apply_remote(id, &markdown, &info.rev, now_unix_ms())
        .map_err(|e| format!("更新正文失败：{e}"))?;
    crate::logging::line(
        "INFO",
        &format!(
            "quiet apply remote id={id} rev={} bytes={}",
            info.rev,
            markdown.len()
        ),
    );
    Ok(outcome)
}

/// 去掉快照头与文末批注清单，只留 Quiet 正文（用 `rfind` 只剥末尾批注段）。
fn version_body(content: &str) -> String {
    let mut body = content.trim_start_matches('\u{feff}');
    if let Some(rest) = body.strip_prefix("<!-- fullfold-quiet-version") {
        if let Some(end) = rest.find("-->") {
            body = rest[end + 3..].trim_start_matches('\n');
        }
    }
    if let Some(end) = body.rfind("\n---\n\n## Quiet 批注（") {
        body = &body[..end];
    }
    let mut out = body.trim_end().to_string();
    out.push('\n');
    out
}

/// 集成测试辅助：验证 `version_body` 只剥末尾批注清单。
#[doc(hidden)]
pub fn version_body_for_test(content: &str) -> String {
    version_body(content)
}

/// 用本地版本快照恢复 Quiet 与 Fullfold 两端正文：
/// 1) 整篇替换 Quiet 正文为单事务；
/// 2) 同步把恢复后的正文写回 Fullfold 本地 `files/content.md`（先备份旧正文、更新 FTS 索引、重锚高亮）
///    并更新 `last_rev = new_rev` + 清空 `pending_remote_rev`，确保双端正文与版本号 100% 一致。
pub(in crate::bg) fn quiet_restore_version(
    backend: &SharedBackend,
    id: &ItemId,
    file: &str,
) -> std::result::Result<crate::api::QuietApplyOutcome, String> {
    let bin = quiet_cli::find_quiet_bin().ok_or_else(|| "未找到 Quiet 连接组件".to_string())?;
    quiet_restore_version_with_bin(backend, &bin, id, file)
}

/// 指定 CLI 的版本恢复入口（集成测试与真实隔离库验证用）。
#[doc(hidden)]
pub fn quiet_restore_version_with_bin(
    backend: &SharedBackend,
    bin: &std::path::Path,
    id: &ItemId,
    file: &str,
) -> std::result::Result<crate::api::QuietApplyOutcome, String> {
    let content = backend
        .quiet_version_read(id, file)
        .map_err(|e| e.to_string())?;
    let body = version_body(&content);
    if body.trim().is_empty() {
        return Err("版本快照正文为空，已拒绝恢复".to_string());
    }
    let item = backend.item(id).map_err(|e| e.to_string())?;
    let doc = item
        .quiet_doc
        .ok_or_else(|| "条目未关联 Quiet 文档".to_string())?;
    let (library, path) = quiet_doc_cli_args(&doc);
    let rev = quiet_cli::restore_markdown(bin, library.as_deref(), &path, &body)?;
    backend
        .quiet_apply_remote(id, &body, &rev, now_unix_ms())
        .map_err(|e| format!("Quiet 已恢复，但写回本地正文失败：{e}"))
}

/// 解析重连时同名库的唯一库根：优先按保存的 `preferred_root` 精确匹配；
/// 若缺失路径且检测到多个同名库，返回 `Err(candidates)` 由调用方明确提示/引导选择，绝不盲取第一个库。
pub fn resolve_relink_library_root(
    libraries: &[quiet_cli::QuietLibrary],
    library_name: &str,
    preferred_root: Option<&str>,
) -> std::result::Result<Option<String>, Vec<quiet_cli::QuietLibrary>> {
    let mut matches: Vec<&quiet_cli::QuietLibrary> = libraries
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

pub(super) fn normalized_block_text(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

pub(super) fn block_occurrence(
    block: &QuietXmlBlock,
    hl: &crate::api::Highlight,
    quote: &str,
) -> usize {
    let total = block.text.matches(quote).count();
    if total <= 1 {
        return 1;
    }
    let mut rel = hl
        .start
        .saturating_sub(block.start)
        .min(block.source_text.len());
    while rel > 0 && !block.source_text.is_char_boundary(rel) {
        rel -= 1;
    }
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

pub(super) enum XmlAnchor {
    Found { reference: String, occurrence: usize },
    Uncommentable,
    NotFound,
}

pub(super) fn map_xml_blocks_to_cli_refs(
    blocks: &[QuietXmlBlock],
    cli_blocks: &[quiet_cli::QuietBlock],
) -> Vec<Option<String>> {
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
            let contains = block.commentable && want.chars().count() >= 8 && got.contains(&want);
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
    refs
}

pub(super) fn resolve_xml_anchor(
    blocks: &[QuietXmlBlock],
    refs: &[Option<String>],
    hl: &crate::api::Highlight,
    quote: &str,
) -> XmlAnchor {
    let mut candidates: Vec<usize> = blocks
        .iter()
        .enumerate()
        .filter(|(bi, block)| {
            block.commentable
                && block.text.contains(quote)
                && block.start <= hl.start
                && hl.start < block.end
                && refs.get(*bi).and_then(|r| r.as_ref()).is_some()
        })
        .map(|(bi, _)| bi)
        .collect();
    if candidates.is_empty() {
        let inside_unmapped_commentable = blocks.iter().enumerate().any(|(bi, block)| {
            block.commentable
                && block.text.contains(quote)
                && block.start <= hl.start
                && hl.start < block.end
                && refs.get(bi).and_then(|r| r.as_ref()).is_none()
        });
        if inside_unmapped_commentable {
            return XmlAnchor::NotFound;
        }
        let inside_known = blocks
            .iter()
            .any(|block| block.end > block.start && block.start <= hl.start && hl.start < block.end);
        if inside_known {
            return XmlAnchor::Uncommentable;
        }
        candidates = blocks
            .iter()
            .enumerate()
            .filter(|(bi, block)| {
                block.commentable
                    && block.text.contains(quote)
                    && refs.get(*bi).and_then(|r| r.as_ref()).is_some()
            })
            .map(|(bi, _)| bi)
            .collect();
    }
    candidates.sort_by_key(|bi| {
        let b = &blocks[*bi];
        (b.end.saturating_sub(b.start), b.start)
    });
    let Some(&bi) = candidates.first() else {
        return XmlAnchor::NotFound;
    };
    let Some(reference) = refs[bi].clone() else {
        return XmlAnchor::NotFound;
    };
    XmlAnchor::Found {
        reference,
        occurrence: block_occurrence(&blocks[bi], hl, quote),
    }
}

/// 核对一篇已关联文档：rev 变化先存版本并标记「待应用」，顺带重试待推批注。
fn sync_linked_entry(
    backend: &SharedBackend,
    tx: &MsgSink,
    bin: &std::path::Path,
    entry: &crate::api::QuietLinkedItem,
    refresh_when_latest: bool,
    sync_gen: u64,
    manual: bool,
) {
    let (library, path) = quiet_doc_cli_args(&entry.doc);
    let library = library.as_deref();
    let mut lost = false;
    let mut version = None;
    let mut changed = false;
    let mut remote_pending = false;
    let mut error: Option<String> = None;
    match quiet_cli::info(bin, library, &path) {
        Ok(info) => {
            if info.rev == entry.doc.last_rev {
                // 正文基线一致：没有待应用改动。手动「立即同步」顺手刷新同步时间，
                // 并清掉可能残留的旧待应用标记（用户在 Quiet 里撤销了改动）。
                if refresh_when_latest || !entry.doc.pending_remote_rev.is_empty() {
                    match backend.quiet_mark_synced(&entry.id, &info.rev) {
                        Ok(_) => changed = true,
                        Err(e) => {
                            error = Some(format!("刷新 Quiet 同步时间失败：{e}"));
                        }
                    }
                }
            } else if info.rev == entry.doc.pending_remote_rev {
                // 已经提示过、用户还没点「更新到本文」：不重复存快照。
                remote_pending = true;
            } else {
                match quiet_cli::read_markdown(bin, library, &path) {
                    Ok(markdown) => {
                        let comments = match quiet_cli::list_comments(bin, library, &path) {
                            Ok(comments) => comments,
                            Err(e) => {
                                crate::logging::line(
                                    "WARN",
                                    &format!("quiet comments failed id={}: {e}", entry.id),
                                );
                                error = Some(format!("读取 Quiet 批注清单失败：{e}"));
                                Vec::new()
                            }
                        };
                        let content = compose_quiet_snapshot(&markdown, &comments);
                        match backend.quiet_save_version(
                            &entry.id,
                            &info.rev,
                            &entry.doc.path,
                            now_unix_ms(),
                            &content,
                            false,
                        ) {
                            Ok(saved) => {
                                version = Some(saved);
                                changed = true;
                                match backend.quiet_mark_remote(&entry.id, &info.rev) {
                                    Ok(_) => remote_pending = true,
                                    Err(e) => {
                                        error = Some(format!("标记 Quiet 新改动失败：{e}"));
                                    }
                                }
                            }
                            Err(e) => {
                                error = Some(format!("保存 Quiet 版本快照失败：{e}"));
                            }
                        }
                    }
                    Err(e) => {
                        crate::logging::line(
                            "WARN",
                            &format!("quiet read failed id={}: {e}", entry.id),
                        );
                        error = Some(format!("读取 Quiet 正文失败：{e}"));
                    }
                }
            }
        }
        Err(e) => {
            if quiet_cli::classify_error(&e) == quiet_cli::QuietErrorKind::DocMissing {
                lost = true;
                crate::logging::line(
                    "WARN",
                    &format!("quiet doc missing id={} path={}: {e}", entry.id, entry.doc.path),
                );
            } else {
                crate::logging::line(
                    "WARN",
                    &format!("quiet info failed id={}: {e}", entry.id),
                );
                error = Some(format!("读取 Quiet 文档信息失败：{e}"));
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
            if let Some(push_error) = outcome.error {
                crate::logging::line(
                    "WARN",
                    &format!("quiet push failed id={}: {push_error}", entry.id),
                );
                error = Some(match error {
                    Some(existing) => format!("{existing}；{push_error}"),
                    None => push_error,
                });
            }
        }
    }
    let item = if changed {
        backend.item(&entry.id).ok()
    } else {
        None
    };
    if let Some(doc) = item.as_ref().and_then(|item| item.quiet_doc.as_ref()) {
        pending = doc.pending.len();
    }
    let _ = tx.send(Msg::QuietSyncItem {
        sync_gen,
        manual,
        id: entry.id.clone(),
        lost,
        version,
        pushed,
        pending,
        remote_pending,
        error,
        item,
    });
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
    quiet_sync_scan_with_bin(backend, &sink, bin, 1);
    let mut out = Vec::new();
    while let Ok(msg) = msg_rx.try_recv() {
        out.push(msg);
    }
    out
}

/// 集成测试辅助：用指定 quiet 可执行文件跑一次单篇同步并收集发出的全部 `Msg`。
#[doc(hidden)]
#[cfg(not(target_family = "wasm"))]
pub fn quiet_sync_doc_collect_for_test(
    backend: &SharedBackend,
    bin: &std::path::Path,
    id: &ItemId,
    manual: bool,
    sync_gen: u64,
) -> Vec<Msg> {
    let (msg_tx, msg_rx) = async_channel::unbounded::<Msg>();
    let (wake_tx, _wake_rx) = async_channel::bounded::<()>(1);
    let sink = MsgSink {
        msgs: msg_tx,
        wake: wake_tx,
    };
    quiet_sync_doc_with_bin(backend, &sink, bin, id, manual, sync_gen);
    let mut out = Vec::new();
    while let Ok(msg) = msg_rx.try_recv() {
        out.push(msg);
    }
    out
}

mod push;
pub(in crate::bg) use push::quiet_push_notes;
pub use push::quiet_push_notes_with_bin;
