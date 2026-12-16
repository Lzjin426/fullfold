//! 外部 Folder 图片标签后台任务：只走库内 `ExternalTagStore`，由单一 bg 线程串行读写。

use std::path::Path;

use std::collections::HashMap;

use super::*;
use fullfold_core::external_tags::{
    ExternalTagStore, ImageTagSnapshot, normalize_tag_name, source_id_for_root,
};
use fullfold_core::quiet_gallery::QuietImage;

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
                    written
                })();
                let _ = self.tx.send(Msg::ExternalFolderTagsEdited {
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
                                duration_ms: 0,
                                favorite: false,
                                source_id: String::new(),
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

/// 主库新建标签前：若该标签此前不在当前标签目录，先清理外部文件夹中同名旧关联，
/// 防止删除后重建同名标签时回挂旧记录。清理失败则中止新建，避免半成功。
#[cfg(not(target_family = "wasm"))]
pub(super) fn purge_stale_tag_before_create(
    backend: &dyn Backend,
    name: &str,
    scope: ScopeFilter,
) -> std::result::Result<(), String> {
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
        .map_err(|e| format!("无法清理旧标签关联：{e}"))?;
    store
        .remove_tag_from_all(&normalized)
        .map(|_| ())
        .map_err(|e| format!("无法清理旧标签关联：{e}"))
}

/// 主库全局删除标签后：同步清理外部文件夹关联中的该标签；失败时报错而非假报成功。
#[cfg(not(target_family = "wasm"))]
pub(super) fn cleanup_deleted_tag(
    root: &Path,
    name: &str,
) -> std::result::Result<(), String> {
    let Some(normalized) = normalize_tag_name(name) else {
        return Ok(());
    };
    let mut store = ExternalTagStore::open(root)
        .map_err(|e| format!("标签已从主库移除，但清理外部文件夹关联失败：{e}"))?;
    store
        .remove_tag_from_all(&normalized)
        .map(|_| ())
        .map_err(|e| format!("标签已从主库移除，但清理外部文件夹关联失败：{e}"))
}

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
        cleanup_deleted_tag(lib.path(), "work").unwrap();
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
}
