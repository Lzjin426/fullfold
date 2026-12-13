//! Quiet comment push and version synchronization.

use super::*;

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
pub(in crate::bg) fn quiet_push_notes(
    backend: &SharedBackend,
    id: &ItemId,
    enqueue: Vec<QuietPendingComment>,
) -> (Option<Item>, usize, usize, Option<String>) {
    let Some(bin) = quiet_cli::find_quiet_bin() else {
        // CLI 不在：新批注也必须先落盘进待推队列，绝不因启动环境而丢。
        let pending = persist_enqueue(backend, id, &enqueue).unwrap_or(enqueue.len());
        return (None, 0, pending, Some("未找到 Quiet 连接组件".into()));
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
pub(in crate::bg) fn quiet_sync_scan(backend: &SharedBackend, tx: &MsgSink) {
    let Some(bin) = quiet_cli::find_quiet_bin() else {
        let _ = tx.send(Msg::QuietScanDone {
            error: Some("未找到 Quiet 连接组件".into()),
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
        sync_linked_entry(backend, tx, bin, &entry);
    }
    let _ = tx.send(Msg::QuietScanDone { error: None });
}

/// 单篇轻量检查：窗口重新获得焦点时只核对当前关联文章，不做全库扫描。
pub(in crate::bg) fn quiet_sync_doc(backend: &SharedBackend, tx: &MsgSink, id: &ItemId) {
    let Some(bin) = quiet_cli::find_quiet_bin() else {
        let _ = tx.send(Msg::QuietScanDone {
            error: Some("未找到 Quiet 连接组件".into()),
        });
        return;
    };
    let entry = match backend.item(id) {
        Ok(item) => match item.quiet_doc {
            Some(doc) => crate::api::QuietLinkedItem {
                id: item.id.clone(),
                title: item.title.clone(),
                doc,
            },
            None => {
                let _ = tx.send(Msg::QuietScanDone { error: None });
                return;
            }
        },
        Err(e) => {
            let _ = tx.send(Msg::QuietScanDone {
                error: Some(err(e)),
            });
            return;
        }
    };
    sync_linked_entry(backend, tx, &bin, &entry);
    let _ = tx.send(Msg::QuietScanDone { error: None });
}

/// 去掉快照头与文末批注清单，只留 Quiet 正文。
fn version_body(content: &str) -> String {
    let mut body = content.trim_start_matches('\u{feff}');
    if let Some(rest) = body.strip_prefix("<!-- fullfold-quiet-version") {
        if let Some(end) = rest.find("-->") {
            body = rest[end + 3..].trim_start_matches('\n');
        }
    }
    if let Some(end) = body.find("\n---\n\n## Quiet 批注（") {
        body = &body[..end];
    }
    let mut out = body.trim_end().to_string();
    out.push('\n');
    out
}

/// 用本地版本快照恢复 Quiet 正文：整篇替换为一个事务，失败不留半套内容。
pub(in crate::bg) fn quiet_restore_version(
    backend: &SharedBackend,
    id: &ItemId,
    file: &str,
) -> std::result::Result<String, String> {
    let content = backend
        .quiet_version_read(id, file)
        .map_err(|e| e.to_string())?;
    let body = version_body(&content);
    let item = backend.item(id).map_err(|e| e.to_string())?;
    let doc = item
        .quiet_doc
        .ok_or_else(|| "条目未关联 Quiet 文档".to_string())?;
    let bin = quiet_cli::find_quiet_bin().ok_or_else(|| "未找到 Quiet 连接组件".to_string())?;
    let (library, path) = quiet_doc_cli_args(&doc);
    let rev = quiet_cli::restore_markdown(&bin, library.as_deref(), &path, &body)?;
    // 恢复正文只更新 rev，不能丢掉尚未推送成功的批注队列。
    backend
        .quiet_note_result(id, &[], doc.pending, Some(rev.clone()))
        .map_err(|e| e.to_string())?;
    Ok(rev)
}

/// 核对一篇已关联文档：rev 变化存版本，顺带重试待推批注。
fn sync_linked_entry(
    backend: &SharedBackend,
    tx: &MsgSink,
    bin: &std::path::Path,
    entry: &crate::api::QuietLinkedItem,
) {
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
    let item = if changed {
        backend.item(&entry.id).ok()
    } else {
        None
    };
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
