//! 外部 Folder 图片标签后台任务：只走库内 `ExternalTagStore`，由单一 bg 线程串行读写。

use std::path::{Path, PathBuf};

use std::collections::HashMap;

use super::*;
use fullfold_core::external_tags::{
    ExternalTagStore, ImageTagSnapshot, normalize_tag_name, source_id_for_root,
};
use fullfold_core::quiet_gallery::QuietImage;

/// 图库删标后的外部清理有效期：按 (库根, 归一化标签名) 绑定删除 id。
#[cfg(not(target_family = "wasm"))]
#[derive(Default)]
pub(super) struct TagCleanupTracker {
    next_delete_id: u64,
    active: HashMap<(PathBuf, String), u64>,
}

#[cfg(not(target_family = "wasm"))]
impl TagCleanupTracker {
    pub(super) fn begin_gallery_delete(&mut self, library_root: &Path, raw_name: &str) -> Option<(String, u64)> {
        let normalized = normalize_tag_name(raw_name)?;
        let next = self.next_delete_id.wrapping_add(1).max(1);
        self.next_delete_id = next;
        self.active.remove(&(library_root.to_path_buf(), normalized.clone()));
        Some((normalized, next))
    }

    pub(super) fn register_partial(&mut self, library_root: &Path, normalized: &str, delete_id: u64) {
        self.active.insert((library_root.to_path_buf(), normalized.to_string()), delete_id);
    }

    pub(super) fn cancel_for_tag(&mut self, library_root: &Path, raw_name: &str) -> Option<u64> {
        let normalized = normalize_tag_name(raw_name)?;
        self.active.remove(&(library_root.to_path_buf(), normalized))
    }

    pub(super) fn finish_if_current(&mut self, library_root: &Path, normalized: &str, delete_id: u64) -> bool {
        let key = (library_root.to_path_buf(), normalized.to_string());
        if self.active.get(&key) == Some(&delete_id) {
            self.active.remove(&key);
            true
        } else {
            false
        }
    }

    pub(super) fn is_active(&self, library_root: &Path, normalized: &str, delete_id: u64) -> bool {
        self.active.get(&(library_root.to_path_buf(), normalized.to_string())) == Some(&delete_id)
    }

    pub(super) fn clear(&mut self) {
        self.active.clear();
    }
}

#[cfg(not(target_family = "wasm"))]
pub(super) enum TagCleanupDecision {
    Clean { name: String },
    Stale,
    Unverifiable(String),
}

/// 后台执行重试清理前的独立确认：库、标准化标签、同一次仍有效的删除缺一不可；
/// 标签已存在/无法确认时绝不写外部标签文件。
#[cfg(not(target_family = "wasm"))]
pub(super) fn decide_tag_cleanup<F>(
    tracker: &TagCleanupTracker,
    current_library_root: Option<&Path>,
    library_root: &Path,
    raw_name: &str,
    delete_id: u64,
    gallery_tag_names: F,
) -> TagCleanupDecision
where
    F: FnOnce() -> std::result::Result<Vec<String>, String>,
{
    if current_library_root != Some(library_root) {
        return TagCleanupDecision::Stale;
    }
    let Some(normalized) = normalize_tag_name(raw_name) else {
        return TagCleanupDecision::Stale;
    };
    // 必须是同一次仍有效的删除（重建/再次删除/重复点击都会使旧 id 失效）。
    if !tracker.is_active(library_root, &normalized, delete_id) {
        return TagCleanupDecision::Stale;
    }
    let tag_names = match gallery_tag_names() {
        Ok(names) => names,
        Err(error) => return TagCleanupDecision::Unverifiable(error),
    };
    // 同名标签已重新存在（含大小写/空白变体）：新关联合法，绝不清理。
    let exists = tag_names.iter().any(|tag| {
        tag.eq_ignore_ascii_case(&normalized)
            || normalize_tag_name(tag).is_some_and(|name| name == normalized)
    });
    if exists {
        return TagCleanupDecision::Stale;
    }
    TagCleanupDecision::Clean { name: normalized }
}

impl Worker {
    fn current_library_root(&self, expected: &Path) -> bool {
        self.backend
            .as_ref()
            .is_some_and(|backend| backend.info().root == expected)
    }

    pub(super) fn run_external_tag_ops(&mut self, job: Job) {
        match job {
            Job::ExternalFolderTagsResolve {
                library_root,
                repo_id,
                source_id,
                root,
                rel,
                generation,
            } => {
                let result = (|| -> std::result::Result<ExternalTagLookupOutcome, String> {
                    if !self.current_library_root(&library_root) {
                        return Err(crate::i18n::t("资料库已切换，已忽略旧结果").to_string());
                    }
                    if source_id_for_root(&root) != source_id {
                        return Err(crate::i18n::t("来源不匹配，已忽略").to_string());
                    }
                    let store = ExternalTagStore::open(&library_root).map_err(err)?;
                    let outcome = match store.resolve_snapshot(&root, &rel) {
                        ImageTagSnapshot::Untagged => ExternalTagLookupOutcome::Untagged,
                        ImageTagSnapshot::Verified(verified) => ExternalTagLookupOutcome::Verified {
                            tags: verified.tags,
                            sha256: verified.sha256,
                        },
                        ImageTagSnapshot::Replaced { sha256 } => {
                            ExternalTagLookupOutcome::Replaced { sha256 }
                        }
                        ImageTagSnapshot::Missing | ImageTagSnapshot::Unavailable => {
                            ExternalTagLookupOutcome::Hidden
                        }
                    };
                    Ok(outcome)
                })();
                let _ = self.tx.send(Msg::ExternalFolderTagsResolved {
                    library_root,
                    repo_id,
                    source_id,
                    rel,
                    generation,
                    result,
                });
            }
            Job::ExternalFolderTagEdit {
                batch_id,
                library_root,
                repo_id,
                source_id,
                root,
                rel,
                tag,
                remove,
                expected_sha256,
                scope,
                generation,
            } => {
                let result = (|| -> std::result::Result<ExternalTagWriteResult, String> {
                    if !self.current_library_root(&library_root) {
                        return Err(crate::i18n::t("资料库已切换，未写入").to_string());
                    }
                    if source_id_for_root(&root) != source_id {
                        return Err(crate::i18n::t("来源不匹配，未写入").to_string());
                    }
                    let normalized = normalize_tag_name(&tag)
                        .ok_or_else(|| crate::i18n::t("标签名无效").to_string())?;
                    let backend = self
                        .backend
                        .as_ref()
                        .ok_or_else(|| crate::i18n::t("尚未打开储存库").to_string())?;
                    if !remove {
                        let exists = backend
                            .tags_for(Some(scope))
                            .map_err(err)?
                            .iter()
                            .any(|t| t.name.eq_ignore_ascii_case(&normalized));
                        if !exists {
                            return Err(crate::i18n::t("只能使用当前图库已有的标签").to_string());
                        }
                    }
                    let mut store = ExternalTagStore::open(&library_root).map_err(err)?;
                    let tag_list = vec![normalized.clone()];
                    let written = if remove {
                        let expected = expected_sha256
                            .ok_or_else(|| crate::i18n::t("缺少内容校验，未写入").to_string())?;
                        match store.resolve_snapshot(&root, &rel) {
                            ImageTagSnapshot::Verified(verified) => {
                                if !verified.sha256.eq_ignore_ascii_case(&expected) {
                                    return Err(stale_content_error());
                                }
                                if !verified
                                    .tags
                                    .iter()
                                    .any(|t| t.eq_ignore_ascii_case(&normalized))
                                {
                                    return Ok(ExternalTagWriteResult {
                                        tags: verified.tags,
                                        sha256: verified.sha256,
                                    });
                                }
                                let remaining: Vec<String> = verified
                                    .tags
                                    .into_iter()
                                    .filter(|t| !t.eq_ignore_ascii_case(&normalized))
                                    .collect();
                                let written = store
                                    .set_image_tags_verified(&root, &rel, &expected, &remaining)
                                    .map_err(err)?;
                                Ok(ExternalTagWriteResult {
                                    tags: written.tags,
                                    sha256: written.sha256,
                                })
                            }
                            ImageTagSnapshot::Replaced { .. } => Err(stale_content_error()),
                            ImageTagSnapshot::Untagged => {
                                Err(crate::i18n::t("该图片当前没有可移除的标签").to_string())
                            }
                            ImageTagSnapshot::Missing | ImageTagSnapshot::Unavailable => {
                                Err(crate::i18n::t("外部图片不可用，未写入").to_string())
                            }
                        }
                    } else if let Some(expected) = expected_sha256 {
                        match store.resolve_snapshot(&root, &rel) {
                            ImageTagSnapshot::Verified(verified) => {
                                if !verified.sha256.eq_ignore_ascii_case(&expected) {
                                    return Err(stale_content_error());
                                }
                                let mut next = verified.tags;
                                if !next.iter().any(|t| t.eq_ignore_ascii_case(&normalized)) {
                                    next.push(normalized);
                                }
                                let written = store
                                    .set_image_tags_verified(&root, &rel, &expected, &next)
                                    .map_err(err)?;
                                Ok(ExternalTagWriteResult {
                                    tags: written.tags,
                                    sha256: written.sha256,
                                })
                            }
                            ImageTagSnapshot::Replaced { sha256 } => {
                                if !sha256.eq_ignore_ascii_case(&expected) {
                                    return Err(stale_content_error());
                                }
                                // 界面只看到隐藏旧标签后的空态：显式加标只写入新标签。
                                let written = store
                                    .set_image_tags_verified(&root, &rel, &expected, &tag_list)
                                    .map_err(err)?;
                                Ok(ExternalTagWriteResult {
                                    tags: written.tags,
                                    sha256: written.sha256,
                                })
                            }
                            ImageTagSnapshot::Untagged => {
                                let written = store
                                    .set_image_tags_verified(&root, &rel, &expected, &tag_list)
                                    .map_err(err)?;
                                Ok(ExternalTagWriteResult {
                                    tags: written.tags,
                                    sha256: written.sha256,
                                })
                            }
                            ImageTagSnapshot::Missing | ImageTagSnapshot::Unavailable => {
                                Err(crate::i18n::t("外部图片不可用，未写入").to_string())
                            }
                        }
                    } else {
                        // 界面核对为无记录：首次打标只读取并校验目标图片本身。
                        let written = store
                            .set_image_tags_fresh(&root, &rel, &tag_list)
                            .map_err(err)?;
                        Ok(ExternalTagWriteResult {
                            tags: written.tags,
                            sha256: written.sha256,
                        })
                    };
                    if let Ok(write) = &written {
                        sync_external_index_tags(&library_root, &source_id, &rel, &write.tags);
                    }
                    written
                })();
                let _ = self.tx.send(Msg::ExternalFolderTagsEdited {
                    batch_id,
                    library_root,
                    repo_id,
                    source_id,
                    rel,
                    tag,
                    remove,
                    generation,
                    result,
                });
            }
            Job::ExternalFolderTagCleanup {
                library_root,
                name,
                delete_id,
            } => {
                let current_root = self.backend.as_ref().map(|b| b.info().root);
                let backend = self.backend.clone();
                let decision = decide_tag_cleanup(
                    &self.tag_cleanups,
                    current_root.as_deref(),
                    &library_root,
                    &name,
                    delete_id,
                    || {
                        let b = backend
                            .as_ref()
                            .ok_or_else(|| crate::i18n::t("尚未打开储存库").to_string())?;
                        let tags = b.tags_for(Some(ScopeFilter::Gallery)).map_err(err)?;
                        Ok(tags.into_iter().map(|t| t.name).collect())
                    },
                );
                let reply_name =
                    normalize_tag_name(&name).unwrap_or_else(|| name.clone());
                let result: std::result::Result<TagCleanupOutcome, String> = match decision {
                    TagCleanupDecision::Clean { name: normalized } => {
                        match cleanup_deleted_tag(&library_root, &normalized, ScopeFilter::Gallery)
                        {
                            Ok(()) => {
                                self.tag_cleanups.finish_if_current(
                                    &library_root,
                                    &normalized,
                                    delete_id,
                                );
                                Ok(TagCleanupOutcome::Cleaned)
                            }
                            Err(error) => Err(error),
                        }
                    }
                    TagCleanupDecision::Stale => Ok(TagCleanupOutcome::Stale),
                    TagCleanupDecision::Unverifiable(error) => Err(crate::i18n::tf("无法确认当前图库标签状态，未清理外部关联：{error}", &[("error", error)])),
                };
                let _ = self.tx.send(Msg::ExternalFolderTagCleanupDone {
                    library_root,
                    name: reply_name,
                    delete_id,
                    result,
                });
            }
            Job::ExternalFolderTagFilter {
                library_root,
                round,
                tags,
                sources,
            } => {
                let result = (|| -> std::result::Result<Vec<ExternalFolderFilterHit>, String> {
                    if !self.current_library_root(&library_root) {
                        return Err(crate::i18n::t("资料库已切换，已取消筛选").to_string());
                    }
                    let store = ExternalTagStore::open(&library_root).map_err(err)?;
                    let mut origins: HashMap<&str, (&str, &Path)> = HashMap::new();
                    let mut allowed: Vec<(&str, &Path)> = Vec::new();
                    for source in &sources {
                        if source_id_for_root(&source.root) != source.source_id {
                            continue;
                        }
                        if origins
                            .insert(source.source_id.as_str(), (&source.repo_id, &source.root))
                            .is_none()
                        {
                            allowed.push((source.source_id.as_str(), source.root.as_path()));
                        }
                    }
                    let hits = store.find_matching_in_sources(&tags, &allowed);
                    let mut out = Vec::with_capacity(hits.len());
                    for hit in hits {
                        let Some(&(repo_id, root)) = origins.get(hit.source_id.as_str()) else {
                            continue;
                        };
                        out.push(ExternalFolderFilterHit {
                            repo_id: repo_id.to_string(),
                            source_id: hit.source_id,
                            root: root.to_path_buf(),
                            image: QuietImage {
                                rel: hit.rel,
                                name: hit.name,
                                mtime: hit.mtime_ms,
                                size: hit.bytes,
                                width: hit.width,
                                height: hit.height,
                                is_video: false,
                                is_screenshot: false,
                                is_live_photo: false,
                                duration_ms: 0,
                                favorite: false,
                                source_id: String::new(),
                                source_tags: Vec::new(),
                                source_folder: String::new(),
                            },
                        });
                    }
                    Ok(out)
                })();
                let _ = self.tx.send(Msg::ExternalFolderTagsFiltered {
                    library_root,
                    round,
                    tags,
                    result,
                });
            }
            _ => unreachable!("job routed to wrong worker"),
        }
    }
}

#[cfg(not(target_family = "wasm"))]
fn stale_content_error() -> String {
    crate::i18n::t("原图内容已变化，已取消写入；请重新核对后再试").to_string()
}

/// 主库标签操作对结果：主库删除成功但外部清理失败时单独区分，绝不混成完全成功或完全失败。
#[cfg(not(target_family = "wasm"))]
pub(super) enum DeleteTagOutcome {
    Done,
    PartialSuccess(String),
}

/// 主库删除标签后按当前空间决定是否清理外部文件夹关联：
/// 外部 Folder 标签只属于 Gallery 空间，Clips 的同名标签创建/删除绝不触碰外部标签文件。
#[cfg(not(target_family = "wasm"))]
pub(super) fn delete_tag_with_external_cleanup(
    backend: &dyn Backend,
    name: &str,
    scope: ScopeFilter,
) -> std::result::Result<DeleteTagOutcome, String> {
    backend.delete_tag(name, scope).map_err(err)?;
    match cleanup_deleted_tag(&backend.info().root, name, scope) {
        Ok(()) => Ok(DeleteTagOutcome::Done),
        Err(warning) => Ok(DeleteTagOutcome::PartialSuccess(warning)),
    }
}

/// 主库新建标签前：仅图库空间且该标签此前不在当前标签目录时，先清理外部文件夹中同名旧关联，
/// 防止删除后重建同名标签时回挂旧记录。剪藏空间绝不触碰或依赖图库外部标签文件；
/// 清理失败则中止新建，避免半成功，且不改写损坏的标签文件。
#[cfg(not(target_family = "wasm"))]
pub(super) fn purge_stale_tag_before_create(
    backend: &dyn Backend,
    name: &str,
    scope: ScopeFilter,
) -> std::result::Result<(), String> {
    if scope != ScopeFilter::Gallery {
        return Ok(());
    }
    let Some(normalized) = normalize_tag_name(name) else {
        return Ok(());
    };
    let exists = backend
        .tags_for(Some(scope))
        .map_err(err)?
        .iter()
        .any(|t| t.name.eq_ignore_ascii_case(&normalized));
    if exists {
        return Ok(());
    }
    let root = backend.info().root;
    let mut store = ExternalTagStore::open(&root)
        .map_err(|e| crate::i18n::tf("无法清理旧标签关联：{error}", &[("error", e.to_string())]))?;
    store
        .remove_tag_from_all(&normalized)
        .map(|_| ())
        .map_err(|e| crate::i18n::tf("无法清理旧标签关联：{error}", &[("error", e.to_string())]))?;
    sync_external_index_tag_removal(&root, &normalized);
    Ok(())
}

/// 外部标签写入成功后增量同步可重建搜索索引中的该图标签（索引不存在时按需创建）。
#[cfg(not(target_family = "wasm"))]
fn sync_external_index_tags(
    library_root: &Path,
    source_id: &str,
    rel: &str,
    tags: &[String],
) {
    if let Ok(mut index) =
        fullfold_core::external_search::ExternalSearchIndex::open(library_root)
    {
        let _ = index.update_item_tags(source_id, rel, tags);
    }
}

/// 全局删标后同步清理可重建搜索索引里的该标签；索引不存在时不无谓创建。
#[cfg(not(target_family = "wasm"))]
fn sync_external_index_tag_removal(root: &Path, normalized: &str) {
    if !fullfold_core::external_search::search_index_path(root).is_file() {
        return;
    }
    if let Ok(mut index) = fullfold_core::external_search::ExternalSearchIndex::open(root) {
        let _ = index.remove_tag_everywhere(normalized);
    }
}

/// 主库全局删除标签后：仅图库空间同步清理外部文件夹关联中的该标签；
/// 失败时报错而非假报成功，损坏的标签文件保持原样不被清空。
#[cfg(not(target_family = "wasm"))]
pub(super) fn cleanup_deleted_tag(
    root: &Path,
    name: &str,
    scope: ScopeFilter,
) -> std::result::Result<(), String> {
    if scope != ScopeFilter::Gallery {
        return Ok(());
    }
    let Some(normalized) = normalize_tag_name(name) else {
        return Ok(());
    };
    let mut store = ExternalTagStore::open(root)
        .map_err(|e| crate::i18n::tf("标签已从主库移除，但清理外部文件夹关联失败：{error}", &[("error", e.to_string())]))?;
    store
        .remove_tag_from_all(&normalized)
        .map(|_| ())
        .map_err(|e| crate::i18n::tf("标签已从主库移除，但清理外部文件夹关联失败：{error}", &[("error", e.to_string())]))?;
    sync_external_index_tag_removal(root, &normalized);
    Ok(())
}

#[cfg(test)]
#[path = "../../tests/unit/tag_cleanup_tests.rs"]
mod tag_cleanup_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use fullfold_core::external_tags::ImageTagResolution;
    use fullfold_core::{Backend, Fullfold};
    use tempfile::tempdir;

    fn write_image(path: &Path, bytes: &[u8]) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, bytes).unwrap();
    }

    #[test]
    fn global_delete_and_recreate_never_reattach_old_external_associations() {
        let lib = tempdir().unwrap();
        let root = tempdir().unwrap();
        write_image(&root.path().join("a.png"), b"image-bytes");
        let backend = Fullfold::open(lib.path()).unwrap();
        let scope = ScopeFilter::Gallery;
        backend.create_tag("work", scope).unwrap();
        let mut store = ExternalTagStore::open(lib.path()).unwrap();
        store
            .set_image_tags(root.path(), "a.png", &["work".into()])
            .unwrap();

        // 已存在的标签再创建时不得误清已有外部关联。
        purge_stale_tag_before_create(&backend, "work", scope).unwrap();
        assert!(matches!(
            store.resolve_image(root.path(), "a.png"),
            ImageTagResolution::Tags(_)
        ));

        // 全局删除标签：主库删除 + 清理外部关联。
        backend.delete_tag("work", scope).unwrap();
        cleanup_deleted_tag(lib.path(), "work", scope).unwrap();
        let store = ExternalTagStore::open(lib.path()).unwrap();
        assert_eq!(
            store.resolve_image(root.path(), "a.png"),
            ImageTagResolution::Untagged
        );

        // 即使清理曾失败/残留旧关联，重建同名标签前也会先清干净，绝不回挂。
        let mut store = ExternalTagStore::open(lib.path()).unwrap();
        store
            .set_image_tags(root.path(), "a.png", &["work".into()])
            .unwrap();
        purge_stale_tag_before_create(&backend, "work", scope).unwrap();
        backend.create_tag("work", scope).unwrap();
        let reopened = ExternalTagStore::open(lib.path()).unwrap();
        assert_eq!(
            reopened.resolve_image(root.path(), "a.png"),
            ImageTagResolution::Untagged
        );
        // 外部文件保持只读不变。
        assert_eq!(std::fs::read(root.path().join("a.png")).unwrap(), b"image-bytes");
    }

    #[test]
    fn clips_tag_create_and_delete_never_touch_or_depend_on_external_store() {
        let lib = tempdir().unwrap();
        let root = tempdir().unwrap();
        write_image(&root.path().join("a.png"), b"clips-isolation");
        let backend = Fullfold::open(lib.path()).unwrap();
        backend.create_tag("work", ScopeFilter::Gallery).unwrap();
        let mut store = ExternalTagStore::open(lib.path()).unwrap();
        store
            .set_image_tags(root.path(), "a.png", &["work".into()])
            .unwrap();
        drop(store);

        // 剪藏空间同名新建：不清理图库外部关联，且不影响图库同名标签。
        purge_stale_tag_before_create(&backend, "work", ScopeFilter::Clips).unwrap();
        backend.create_tag("work", ScopeFilter::Clips).unwrap();
        let mut store = ExternalTagStore::open(lib.path()).unwrap();
        assert_eq!(
            tags_of_image(&store, root.path(), "a.png"),
            Some(vec!["work".to_string()])
        );

        // 剪藏空间删除同名标签：不清理图库外部关联，也不删图库同名标签。
        backend.delete_tag("work", ScopeFilter::Clips).unwrap();
        let outcome =
            delete_tag_with_external_cleanup(&backend, "work", ScopeFilter::Clips).unwrap();
        assert!(matches!(outcome, DeleteTagOutcome::Done));
        assert_eq!(
            store.resolve_image(root.path(), "a.png"),
            ImageTagResolution::Tags(vec!["work".into()])
        );
        assert!(backend
            .tags_for(Some(ScopeFilter::Gallery))
            .unwrap()
            .iter()
            .any(|t| t.name == "work"));

        // 外部标签文件损坏时，剪藏空间的新建/删除仍不得读取、依赖或改写它。
        let store_path = fullfold_core::external_tags::tag_store_path(lib.path());
        let broken = b"{broken-external-tags";
        std::fs::write(&store_path, broken).unwrap();
        purge_stale_tag_before_create(&backend, "new-in-clips", ScopeFilter::Clips).unwrap();
        backend.create_tag("new-in-clips", ScopeFilter::Clips).unwrap();
        let outcome =
            delete_tag_with_external_cleanup(&backend, "new-in-clips", ScopeFilter::Clips)
                .unwrap();
        assert!(matches!(outcome, DeleteTagOutcome::Done));
        assert_eq!(std::fs::read(&store_path).unwrap(), broken);
    }

    #[test]
    fn partial_delete_distinguishes_cleanup_failure_and_keeps_corrupt_store() {
        let lib = tempdir().unwrap();
        let root = tempdir().unwrap();
        write_image(&root.path().join("a.png"), b"partial-success");
        let backend = Fullfold::open(lib.path()).unwrap();
        let scope = ScopeFilter::Gallery;
        backend.create_tag("work", scope).unwrap();
        let mut store = ExternalTagStore::open(lib.path()).unwrap();
        store
            .set_image_tags(root.path(), "a.png", &["work".into()])
            .unwrap();
        let valid_bytes =
            std::fs::read(fullfold_core::external_tags::tag_store_path(lib.path())).unwrap();
        drop(store);

        // 主库删除成功，但外部标签文件损坏：区分为部分成功，而不是完全成功或整体失败；
        // 损坏文件保持原字节，不被清空或重建。
        let store_path = fullfold_core::external_tags::tag_store_path(lib.path());
        let broken = b"{not-json";
        std::fs::write(&store_path, broken).unwrap();
        let outcome = delete_tag_with_external_cleanup(&backend, "work", scope).unwrap();
        let DeleteTagOutcome::PartialSuccess(warning) = outcome else {
            panic!("外部清理失败必须区分为部分成功");
        };
        assert!(warning.contains("清理外部文件夹关联失败"));
        assert!(!backend
            .tags_for(Some(scope))
            .unwrap()
            .iter()
            .any(|t| t.name == "work"));
        assert_eq!(std::fs::read(&store_path).unwrap(), broken);

        // 损坏文件恢复为可解析的旧记录后，重试清理成功；重建同名标签前仍先清旧关联，
        // 绝不静默回挂，也不让损坏文件阻塞图库新建的依据丢失。
        std::fs::write(&store_path, &valid_bytes).unwrap();
        cleanup_deleted_tag(lib.path(), "work", scope).unwrap();
        let reopened = ExternalTagStore::open(lib.path()).unwrap();
        assert_eq!(
            reopened.resolve_image(root.path(), "a.png"),
            ImageTagResolution::Untagged
        );

        std::fs::write(&store_path, &valid_bytes).unwrap();
        purge_stale_tag_before_create(&backend, "work", scope).unwrap();
        backend.create_tag("work", scope).unwrap();
        let reopened = ExternalTagStore::open(lib.path()).unwrap();
        assert_eq!(
            reopened.resolve_image(root.path(), "a.png"),
            ImageTagResolution::Untagged
        );

        // 清理失败中止图库新建同名标签：不误建、不改写损坏文件。
        backend.delete_tag("work", scope).unwrap();
        cleanup_deleted_tag(lib.path(), "work", scope).unwrap();
        std::fs::write(&store_path, broken).unwrap();
        let err = purge_stale_tag_before_create(&backend, "work", scope).unwrap_err();
        assert!(err.contains("无法清理旧标签关联"));
        assert!(!backend
            .tags_for(Some(scope))
            .unwrap()
            .iter()
            .any(|t| t.name == "work"));
        assert_eq!(std::fs::read(&store_path).unwrap(), broken);
    }

    fn tags_of_image(
        store: &ExternalTagStore,
        root: &Path,
        rel: &str,
    ) -> Option<Vec<String>> {
        store.resolve_image(root, rel).visible_tags().map(|tags| tags.to_vec())
    }
}
