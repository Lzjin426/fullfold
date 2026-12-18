//! 外部文件夹图片标签关联的数据层（当前仅服务 `ExternalRepoKind::Folder`）。
//!
//! 硬边界：
//! - 唯一写入位置是当前 Fullfold 库的 `<meta_dir>/external-tags.json`（沿用 `.fullfold` / `.tuxia`
//!   规则），按库隔离、原子写入；外部文件夹只读，绝不修改、改名或删除外部文件。
//! - 来源标识 `fes_<32 位十六进制>` 由规范化后的挂载路径做不可逆 SHA-256 得到，
//!   元数据文件中不保存外部绝对路径，离线与重连时也不需要重新解析真实路径。
//! - 标签复用主库 `normalize_tags` 规范与多标签同时满足（AND）语义，不维护第二套标签目录。
//! - 仅在明确给目标图片打标、或核对已打标图片时按需读取该文件并流式计算 SHA-256；
//!   未打标图片不读文件，也不遍历目录。云端占位文件（Windows 离线/回源属性、macOS
//!   `SF_DATALESS`）在打开前直接按不可用处理，绝不为打标或重连触发下载。
//! - 内容摘要不一致（含同名、同大小、同 mtime 的替换）不套用旧标签但保留记录；离线、未授权
//!   或文件缺失时同样不展示旧标签且不删除记录；改名/移动不按内容猜测。
//! - 与主库 `library.json` / `item.json` / 索引的跨文件联动（标签创建、全局删除、重命名、
//!   跨文件事务）不在本层内：接入时由上层统一协调，避免出现第二套标签体系或半写状态。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::api::{CoreError, Result};
use crate::meta_dir;
use crate::quiet_gallery::{is_image_ext, strip_verbatim_path};
use crate::util::{atomic_write_json, has_windows_drive_prefix, hex_lower, normalize_tags};

/// 当前库内保存外部文件夹标签关联的元数据文件名。
pub const TAG_STORE_FILE: &str = "external-tags.json";
/// 元数据文件格式版本；不认识或损坏的文件按错误处理，不自动清空重写。
pub const TAG_STORE_VERSION: u32 = 1;
/// 来源标识前缀；后接规范化路径哈希的前 128 位十六进制，不含原始路径文本。
pub const SOURCE_ID_PREFIX: &str = "fes_";

const SOURCE_ID_DOMAIN: &[u8] = b"fullfold-external-folder-source-v1\n";

/// 当前库的外部文件夹标签元数据文件路径（沿用 `.fullfold` / 旧 `.tuxia` 迁移规则）。
pub fn tag_store_path(library_root: &Path) -> PathBuf {
    meta_dir(library_root).join(TAG_STORE_FILE)
}

/// 计算外部文件夹的稳定来源标识（`fes_<32 位十六进制>`）。
///
/// 只做词法规范化（统一 `/`、剥离 Windows verbatim 前缀、去尾斜杠、Windows 忽略大小写），
/// 不访问文件系统：文件夹离线、重连或从未挂载时对同一配置路径得到同一标识，且标识不暴露路径。
pub fn source_id_for_root(root: &Path) -> String {
    let mut hasher = Sha256::new();
    hasher.update(SOURCE_ID_DOMAIN);
    hasher.update(normalize_source_text(root).as_bytes());
    let digest = hex_lower(&hasher.finalize());
    format!("{SOURCE_ID_PREFIX}{}", &digest[..32])
}

/// 单张外部图片标签的可见性结论。
///
/// 只有 [`ImageTagResolution::Tags`] 允许展示标签；其余状态都必须对界面隐藏旧标签，
/// 但都不代表记录被删除（记录仍保留在库内，待文件恢复且内容一致后重新可见）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImageTagResolution {
    /// 该来源与相对位置没有标签记录（不读取文件）。
    Untagged,
    /// 文件可读且内容摘要与打标时一致，返回归一化后的标签。
    Tags(Vec<String>),
    /// 文件仍在原位置，但内容摘要已变化（包含同名同大小同 mtime 的替换）。
    Replaced,
    /// 来源文件夹可用，但原相对位置已找不到文件（删除或改名移动）。
    Missing,
    /// 来源离线、未授权、文件不可读、是云占位、越界/符号链接或不是本地可读图片。
    Unavailable,
}

impl ImageTagResolution {
    /// 仅内容核对通过时返回标签；其余状态一律返回 `None`。
    pub fn visible_tags(&self) -> Option<&[String]> {
        match self {
            Self::Tags(tags) => Some(tags),
            _ => None,
        }
    }
}

/// 内容核对通过后的图片标签快照：标签 + 与记录一致的当前文件摘要。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifiedImageTags {
    /// 归一化后的标签。
    pub tags: Vec<String>,
    /// 当前文件流式 SHA-256（与标签记录一致）。
    pub sha256: String,
}

/// 解析一张外部图片标签时的完整状态（含当前内容摘要，供受保护写入复用）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImageTagSnapshot {
    /// 没有标签记录（不读盘）。
    Untagged,
    /// 文件可读且内容与记录一致。
    Verified(VerifiedImageTags),
    /// 文件可读但内容已变化（原记录仍保留在库内）。
    Replaced {
        /// 当前可读文件的新内容摘要。
        sha256: String,
    },
    /// 原相对位置的本地文件缺失。
    Missing,
    /// 来源不可用、越界、云占位或不可读。
    Unavailable,
}

/// 与主库 `create_tag` 一致的单个标签归一化（去 `#`、trim、小写）；
/// 复用跨端共享纯函数，桌面外部标签 API 路径保持不变。
pub use crate::api::normalize_tag_name;

/// 按标签跨文件夹筛选命中的已核对图片（来源 + 相对路径共同标识）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaggedImageMatch {
    /// 来源标识（外部文件夹路径哈希）。
    pub source_id: String,
    /// 相对来源根的路径（`/` 分隔）。
    pub rel: String,
    /// 文件名（含扩展名）。
    pub name: String,
    /// 文件修改时间（Unix 毫秒）。
    pub mtime_ms: i64,
    /// 文件字节数。
    pub bytes: u64,
    /// 像素宽（仅头部解析，失败为 0）。
    pub width: u32,
    /// 像素高（仅头部解析，失败为 0）。
    pub height: u32,
}

/// 跨文件夹标签查找的候选图片引用。
///
/// 由调用方从已挂载且获授权的 `Folder` 仓库扫描结果构造；`root` 只用于当前运行时按需
/// 核对文件，不会被写入元数据文件。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FolderImageRef<'a> {
    /// 所属 `Folder` 仓库根路径。
    pub root: &'a Path,
    /// 相对仓库根的路径（现有扫描产出的 `/` 分隔相对路径）。
    pub rel: &'a str,
}

/// 判断图片标签是否同时包含全部所选标签（AND，复用主库规范化语义）。
///
/// 所选标签为空表示没有标签约束，返回 `true`，与主库 `Filter.tags` 为空时一致。
pub fn tags_match_all(image_tags: &[String], selected_tags: &[String]) -> bool {
    let selected = normalize_tags(selected_tags);
    if selected.is_empty() {
        return true;
    }
    let image = normalize_tags(image_tags);
    selected.iter().all(|tag| image.contains(tag))
}

/// 当前库的外部文件夹标签关联表（库内隔离，读写 `external-tags.json`）。
#[derive(Clone, Debug)]
pub struct ExternalTagStore {
    library_root: PathBuf,
    data: TagFile,
}

impl ExternalTagStore {
    /// 从当前库加载；文件不存在得到空表，损坏或版本未知返回错误且不改写磁盘文件。
    pub fn open(library_root: &Path) -> Result<Self> {
        let data = load_tag_file(library_root)?;
        Ok(Self {
            library_root: library_root.to_path_buf(),
            data,
        })
    }

    /// 重新从磁盘加载（失败时保留旧内存，不覆盖磁盘）。
    pub fn reload(&mut self) -> Result<()> {
        self.data = load_tag_file(&self.library_root)?;
        Ok(())
    }

    /// 明确设置一张外部图片的标签（覆盖原标签）；空标签视为明确移除该图关联。
    ///
    /// 只读取并核对这一张目标图片：必须是来源文件夹内、非符号链接、非云占位的本地可读图片；
    /// 记录内容摘要与归一化标签后原子写入库内元数据文件。不会改动外部文件。
    pub fn set_image_tags(
        &mut self,
        folder_root: &Path,
        rel: &str,
        tags: &[String],
    ) -> Result<Vec<String>> {
        let Some(rel) = normalize_rel(rel) else {
            return Err(CoreError::Unsupported("外部图片相对路径无效".to_string()));
        };
        let normalized = normalize_tags(tags);
        if normalized.is_empty() {
            let source_id = source_id_for_root(folder_root);
            self.remove_record(&source_id, &rel)?;
            return Ok(normalized);
        }
        let identity = match probe_local_image(folder_root, &rel) {
            Ok(identity) => identity,
            Err(ProbeIssue::Missing) => {
                return Err(CoreError::NotFound(format!("外部图片不存在：{rel}")));
            }
            Err(ProbeIssue::Unavailable(reason)) => {
                return Err(CoreError::Unsupported(format!(
                    "外部图片不可打标：{reason}（{rel}）"
                )));
            }
        };
        let source_id = source_id_for_root(folder_root);
        let record = ImageTagRecord {
            tags: normalized.clone(),
            sha256: identity.sha256,
            bytes: identity.bytes,
            mtime_ms: identity.mtime_ms,
        };
        let mut next = self.data.clone();
        next.sources
            .entry(source_id)
            .or_default()
            .images
            .insert(rel, record);
        self.persist(next)?;
        Ok(normalized)
    }

    /// 对没有旧记录的图片首次打标：核对目标图片后写入并返回摘要（供后续受保护编辑使用）。
    pub fn set_image_tags_fresh(
        &mut self,
        folder_root: &Path,
        rel: &str,
        tags: &[String],
    ) -> Result<VerifiedImageTags> {
        let Some(rel) = normalize_rel(rel) else {
            return Err(CoreError::Unsupported("外部图片相对路径无效".to_string()));
        };
        let normalized = normalize_tags(tags);
        if normalized.is_empty() {
            return Err(CoreError::Unsupported("标签不能为空".to_string()));
        }
        let identity = match probe_local_image(folder_root, &rel) {
            Ok(identity) => identity,
            Err(ProbeIssue::Missing) => {
                return Err(CoreError::NotFound(format!("外部图片不存在：{rel}")));
            }
            Err(ProbeIssue::Unavailable(reason)) => {
                return Err(CoreError::Unsupported(format!(
                    "外部图片不可打标：{reason}（{rel}）"
                )));
            }
        };
        let source_id = source_id_for_root(folder_root);
        let record = ImageTagRecord {
            tags: normalized.clone(),
            sha256: identity.sha256.clone(),
            bytes: identity.bytes,
            mtime_ms: identity.mtime_ms,
        };
        let mut next = self.data.clone();
        next.sources
            .entry(source_id)
            .or_default()
            .images
            .insert(rel, record);
        self.persist(next)?;
        Ok(VerifiedImageTags {
            tags: normalized,
            sha256: identity.sha256,
        })
    }

    /// 读取指定来源已保存的全部图片标签记录（不访问文件系统，不核对内容）。
    ///
    /// 仅供本机可重建搜索索引在同步时按需核对使用；不会修改或删除任何记录。
    pub fn stored_tags_for_source(&self, source_id: &str) -> Vec<StoredImageTags> {
        let Some(source) = self.data.sources.get(source_id) else {
            return Vec::new();
        };
        source
            .images
            .iter()
            .filter(|(_, record)| !record.tags.is_empty())
            .map(|(rel, record)| StoredImageTags {
                rel: rel.clone(),
                tags: normalize_tags(&record.tags),
                sha256: record.sha256.clone(),
                bytes: record.bytes,
                mtime_ms: record.mtime_ms,
            })
            .collect()
    }

    /// 明确移除一张外部图片的标签关联（不读取、不改动外部文件）。
    ///
    /// 仅用于用户明确的单图去标；离线、未授权或核对失败时不得调用本方法清理记录。
    pub fn clear_image_tags(&mut self, folder_root: &Path, rel: &str) -> Result<bool> {
        let Some(rel) = normalize_rel(rel) else {
            return Err(CoreError::Unsupported("外部图片相对路径无效".to_string()));
        };
        let source_id = source_id_for_root(folder_root);
        self.remove_record(&source_id, &rel)
    }

    /// 按需核对并解析一张外部图片的标签可见性（含当前摘要）。
    ///
    /// 没有记录时直接返回 [`ImageTagSnapshot::Untagged`]，不访问文件系统；有记录时才
    /// 检查来源与文件是否可读、内容摘要是否仍一致。整个过程只读，不会清空或改写记录。
    pub fn resolve_snapshot(&self, folder_root: &Path, rel: &str) -> ImageTagSnapshot {
        let Some(rel) = normalize_rel(rel) else {
            return ImageTagSnapshot::Unavailable;
        };
        let source_id = source_id_for_root(folder_root);
        let Some(record) = self
            .data
            .sources
            .get(&source_id)
            .and_then(|source| source.images.get(&rel))
        else {
            return ImageTagSnapshot::Untagged;
        };
        if record.tags.is_empty() {
            return ImageTagSnapshot::Untagged;
        }
        match probe_local_image(folder_root, &rel) {
            Ok(identity) if identity.sha256.eq_ignore_ascii_case(&record.sha256) => {
                ImageTagSnapshot::Verified(VerifiedImageTags {
                    tags: normalize_tags(&record.tags),
                    sha256: identity.sha256,
                })
            }
            Ok(identity) => ImageTagSnapshot::Replaced {
                sha256: identity.sha256,
            },
            Err(ProbeIssue::Missing) => ImageTagSnapshot::Missing,
            Err(ProbeIssue::Unavailable(_)) => ImageTagSnapshot::Unavailable,
        }
    }

    /// 按需核对并解析一张外部图片的标签可见性。
    ///
    /// 没有记录时直接返回 [`ImageTagResolution::Untagged`]，不访问文件系统；有记录时才
    /// 检查来源与文件是否可读、内容摘要是否仍一致。整个过程只读，不会清空或改写记录。
    pub fn resolve_image(&self, folder_root: &Path, rel: &str) -> ImageTagResolution {
        match self.resolve_snapshot(folder_root, rel) {
            ImageTagSnapshot::Untagged => ImageTagResolution::Untagged,
            ImageTagSnapshot::Verified(verified) => ImageTagResolution::Tags(verified.tags),
            ImageTagSnapshot::Replaced { .. } => ImageTagResolution::Replaced,
            ImageTagSnapshot::Missing => ImageTagResolution::Missing,
            ImageTagSnapshot::Unavailable => ImageTagResolution::Unavailable,
        }
    }

    /// 受保护的显式写入：仅当当前文件内容摘要与调用方已核对的 `expected_sha256` 一致时
    /// 才覆盖/移除该图的标签关联；内容已变化、缺失或不可用时报错且不改写磁盘记录。
    ///
    /// 空标签数组表示明确移除该图关联（不读取其它图片）。写入失败时原子落盘不生效，
    /// 内存与磁盘旧记录保持原样。
    pub fn set_image_tags_verified(
        &mut self,
        folder_root: &Path,
        rel: &str,
        expected_sha256: &str,
        tags: &[String],
    ) -> Result<VerifiedImageTags> {
        let Some(rel) = normalize_rel(rel) else {
            return Err(CoreError::Unsupported("外部图片相对路径无效".to_string()));
        };
        let normalized = normalize_tags(tags);
        let identity = match probe_local_image(folder_root, &rel) {
            Ok(identity) => identity,
            Err(ProbeIssue::Missing) => {
                return Err(CoreError::NotFound(format!("外部图片不存在：{rel}")));
            }
            Err(ProbeIssue::Unavailable(reason)) => {
                return Err(CoreError::Unsupported(format!(
                    "外部图片不可写入标签：{reason}（{rel}）"
                )));
            }
        };
        if !identity.sha256.eq_ignore_ascii_case(expected_sha256) {
            return Err(CoreError::Unsupported(
                "原图内容已变化，已取消写入；请重新核对后再试".to_string(),
            ));
        }
        let source_id = source_id_for_root(folder_root);
        let sha256 = identity.sha256;
        if normalized.is_empty() {
            self.remove_record(&source_id, &rel)?;
            return Ok(VerifiedImageTags {
                tags: normalized,
                sha256,
            });
        }
        let record = ImageTagRecord {
            tags: normalized.clone(),
            sha256: sha256.clone(),
            bytes: identity.bytes,
            mtime_ms: identity.mtime_ms,
        };
        let mut next = self.data.clone();
        next.sources
            .entry(source_id)
            .or_default()
            .images
            .insert(rel, record);
        self.persist(next)?;
        Ok(VerifiedImageTags {
            tags: normalized,
            sha256,
        })
    }

    /// 全局删除标签时清理所有外部文件夹关联中的该标签。
    ///
    /// 仅修改库内 `external-tags.json`（保留其它标签与内容摘要）；只删除该标签的记录，
    /// 其它记录原样保留。返回受影响记录数；写入失败时不改写磁盘与内存旧记录。
    pub fn remove_tag_from_all(&mut self, tag: &str) -> Result<usize> {
        let Some(normalized) = normalize_tag_name(tag) else {
            return Ok(0);
        };
        let mut next = self.data.clone();
        let mut changed = 0usize;
        for source in next.sources.values_mut() {
            let mut emptied = Vec::new();
            for (rel, record) in source.images.iter_mut() {
                let before = record.tags.len();
                record.tags.retain(|existing| !existing.eq_ignore_ascii_case(&normalized));
                if record.tags.len() != before {
                    changed += 1;
                }
                if record.tags.is_empty() {
                    emptied.push(rel.clone());
                }
            }
            for rel in emptied {
                source.images.remove(&rel);
            }
        }
        next.sources.retain(|_, source| !source.images.is_empty());
        if changed > 0 {
            self.persist(next)?;
        }
        Ok(changed)
    }

    /// 跨文件夹按标签查找：只返回全部所选标签都命中的候选图片（AND）。
    ///
    /// 不会遍历目录或读取未打标图片；存储标签不满足所选条件的候选也不会触发读盘。
    /// 所选标签为空时不做标签约束（返回全部候选），与主库 `Filter.tags` 语义一致。
    pub fn find_matching<'a>(
        &self,
        selected_tags: &[String],
        candidates: &[FolderImageRef<'a>],
    ) -> Vec<FolderImageRef<'a>> {
        let selected = normalize_tags(selected_tags);
        if selected.is_empty() {
            return candidates.to_vec();
        }
        let mut matched = Vec::new();
        for candidate in candidates {
            let Some(rel) = normalize_rel(candidate.rel) else {
                continue;
            };
            let source_id = source_id_for_root(candidate.root);
            let Some(record) = self
                .data
                .sources
                .get(&source_id)
                .and_then(|source| source.images.get(&rel))
            else {
                continue;
            };
            let record_tags = normalize_tags(&record.tags);
            if record_tags.is_empty() || !selected.iter().all(|tag| record_tags.contains(tag)) {
                continue;
            }
            // 仅在存储标签已满足所选条件时核对内容；替换、离线或不可读都不返回旧结果。
            if let Ok(identity) = probe_local_image(candidate.root, &rel)
                && identity.sha256.eq_ignore_ascii_case(&record.sha256)
            {
                matched.push(*candidate);
            }
        }
        matched
    }

    /// 按标签跨已授权来源查找：只遍历调用方给出的允许来源中的**已打标记录**，
    /// 且仅对存储标签已满足全部所选标签（AND）的候选按需核对内容摘要；
    /// 未打标图片、未授权来源与未挂载来源都不会被读取或扫描。
    ///
    /// 所选标签为空时不做标签约束（仍只返回已打标且核对通过的记录），与主库
    /// `Filter.tags` 空值语义一致；返回顺序按来源顺序、同来源内按相对路径稳定排序。
    pub fn find_matching_in_sources(
        &self,
        selected_tags: &[String],
        sources: &[(&str, &Path)],
    ) -> Vec<TaggedImageMatch> {
        let selected = normalize_tags(selected_tags);
        let mut out = Vec::new();
        let mut seen_sources = std::collections::BTreeSet::new();
        for (source_id, root) in sources {
            if !seen_sources.insert(*source_id) {
                continue;
            }
            let Some(source) = self.data.sources.get(*source_id) else {
                continue;
            };
            for (rel, record) in &source.images {
                let record_tags = normalize_tags(&record.tags);
                if record_tags.is_empty() {
                    continue;
                }
                if !selected.is_empty()
                    && !selected.iter().all(|tag| record_tags.contains(tag))
                {
                    continue;
                }
                // 仅对实际候选按需核对内容；替换、离线、缺失或云占位都跳过且不改记录。
                let Ok(identity) = probe_local_image(root, rel) else {
                    continue;
                };
                if !identity.sha256.eq_ignore_ascii_case(&record.sha256) {
                    continue;
                }
                let path = rel_path(root, rel);
                let (width, height) =
                    crate::quiet_image_size::image_size(&path).unwrap_or((0, 0));
                out.push(TaggedImageMatch {
                    source_id: (*source_id).to_string(),
                    rel: rel.clone(),
                    name: rel.rsplit('/').next().unwrap_or(rel).to_string(),
                    mtime_ms: identity.mtime_ms,
                    bytes: identity.bytes,
                    width,
                    height,
                });
            }
        }
        out
    }

    fn remove_record(&mut self, source_id: &str, rel: &str) -> Result<bool> {
        let mut next = self.data.clone();
        let removed = remove_record_from(&mut next, source_id, rel);
        if !removed {
            return Ok(false);
        }
        self.persist(next)?;
        Ok(true)
    }

    fn persist(&mut self, next: TagFile) -> Result<()> {
        let path = tag_store_path(&self.library_root);
        atomic_write_json(&path, &next)?;
        self.data = next;
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct TagFile {
    schema_version: u32,
    #[serde(default)]
    sources: BTreeMap<String, SourceTags>,
}

impl Default for TagFile {
    fn default() -> Self {
        Self {
            schema_version: TAG_STORE_VERSION,
            sources: BTreeMap::new(),
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct SourceTags {
    #[serde(default)]
    images: BTreeMap<String, ImageTagRecord>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct ImageTagRecord {
    tags: Vec<String>,
    sha256: String,
    bytes: u64,
    mtime_ms: i64,
}

/// 单张本地外部图片的只读核对结果（内容摘要 + 文件元信息）。
pub struct LocalImageIdentity {
    /// 文件字节数。
    pub bytes: u64,
    /// 文件修改时间（Unix 毫秒）。
    pub mtime_ms: i64,
    /// 流式计算得到的文件内容 SHA-256（小写十六进制）。
    pub sha256: String,
}

/// 只读核对外部图片失败的原因。
pub enum ProbeIssue {
    /// 文件在原相对位置缺失。
    Missing,
    /// 来源不可用、越界、符号链接、云端占位、不可读或不是受支持图片。
    Unavailable(&'static str),
}

/// 外部标签存储中被记录的一张图片（只含元数据，不读取原文件）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredImageTags {
    /// 相对来源根的路径（`/` 分隔）。
    pub rel: String,
    /// 归一化后的标签列表。
    pub tags: Vec<String>,
    /// 打标时记录的内容 SHA-256。
    pub sha256: String,
    /// 打标时记录的文件字节数。
    pub bytes: u64,
    /// 打标时记录的文件修改时间（Unix 毫秒）。
    pub mtime_ms: i64,
}

fn load_tag_file(library_root: &Path) -> Result<TagFile> {
    let path = tag_store_path(library_root);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(TagFile::default()),
        Err(error) => return Err(CoreError::Io(error)),
    };
    let file: TagFile = serde_json::from_slice(&bytes)
        .map_err(|error| CoreError::Corrupt(format!("{} 解析失败：{error}", path.display())))?;
    if file.schema_version != TAG_STORE_VERSION {
        return Err(CoreError::Corrupt(format!(
            "{} 的 schema_version={} 不受支持",
            path.display(),
            file.schema_version
        )));
    }
    Ok(file)
}

fn remove_record_from(data: &mut TagFile, source_id: &str, rel: &str) -> bool {
    let Some(source) = data.sources.get_mut(source_id) else {
        return false;
    };
    let removed = source.images.remove(rel).is_some();
    if source.images.is_empty() {
        data.sources.remove(source_id);
    }
    removed
}

fn normalize_source_text(root: &Path) -> String {
    let raw = root.to_string_lossy();
    let mut text = raw.replace('\\', "/");
    if let Some(rest) = text.strip_prefix("//?/UNC/") {
        text = format!("//{rest}");
    } else if let Some(rest) = text.strip_prefix("//?/") {
        text = rest.to_string();
    }
    while text.len() > 1 && text.ends_with('/') {
        text.pop();
    }
    if cfg!(windows) {
        text = text.to_ascii_lowercase();
    }
    text
}

fn rel_path(root: &Path, rel: &str) -> PathBuf {
    let mut path = root.to_path_buf();
    for segment in rel.split('/') {
        path.push(segment);
    }
    path
}

fn normalize_rel(rel: &str) -> Option<String> {
    if rel.is_empty() {
        return None;
    }
    let normalized = rel.replace('\\', "/");
    if normalized.starts_with('/') || has_windows_drive_prefix(&normalized) {
        return None;
    }
    let mut segments = Vec::new();
    for segment in normalized.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." || segment.contains('\0') {
            return None;
        }
        #[cfg(windows)]
        if segment.contains(':') {
            return None;
        }
        segments.push(segment);
    }
    Some(segments.join("/"))
}

/// 判断给定路径当前是否为云端占位文件（不打开文件内容）。
pub fn path_is_cloud_placeholder(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .map(|meta| metadata_is_cloud_placeholder(&meta))
        .unwrap_or(false)
}

/// 只读校验一张本地外部图片的路径与属性，不读取内容。
///
/// 拒绝无效相对路径/越界、来源不可用、缺失、符号链接、非普通文件与云端占位；
/// 通过时返回规范化真实路径与属性。
fn validated_local_image_file(
    root: &Path,
    rel: &str,
) -> std::result::Result<(PathBuf, std::fs::Metadata), ProbeIssue> {
    let rel = normalize_rel(rel).ok_or(ProbeIssue::Unavailable("外部图片相对路径无效"))?;
    let root_meta =
        std::fs::metadata(root).map_err(|_| ProbeIssue::Unavailable("外部文件夹不可用"))?;
    if !root_meta.is_dir() {
        return Err(ProbeIssue::Unavailable("外部文件夹不可用"));
    }
    let canonical_root = std::fs::canonicalize(root)
        .map_err(|_| ProbeIssue::Unavailable("外部文件夹不可用"))?;
    let canonical_root = strip_verbatim_path(&canonical_root);
    let path = rel_path(root, &rel);
    let meta = match std::fs::symlink_metadata(&path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(ProbeIssue::Missing);
        }
        Err(_) => return Err(ProbeIssue::Unavailable("无法读取文件属性")),
    };
    if meta.file_type().is_symlink() {
        return Err(ProbeIssue::Unavailable("符号链接不参与标签关联"));
    }
    if !meta.is_file() {
        return Err(ProbeIssue::Unavailable("目标不是普通文件"));
    }
    if metadata_is_cloud_placeholder(&meta) {
        return Err(ProbeIssue::Unavailable("云端占位文件不自动下载"));
    }
    let ext = Path::new(&rel)
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("");
    if !is_image_ext(ext) {
        return Err(ProbeIssue::Unavailable("目标不是支持的图片格式"));
    }
    let canonical_target = std::fs::canonicalize(&path)
        .map_err(|_| ProbeIssue::Unavailable("无法解析文件真实路径"))?;
    let canonical_target = strip_verbatim_path(&canonical_target);
    if !canonical_target.starts_with(&canonical_root) {
        return Err(ProbeIssue::Unavailable("目标路径越出外部文件夹"));
    }
    Ok((canonical_target, meta))
}

/// 只读核对单张本地图片并流式计算内容摘要；任何不可用情况都不读取内容。
pub fn probe_local_image(root: &Path, rel: &str) -> std::result::Result<LocalImageIdentity, ProbeIssue> {
    let (canonical_target, meta) = validated_local_image_file(root, rel)?;
    let mtime_ms = metadata_mtime_ms(&meta);
    let (bytes, sha256) = crate::util::sha256_file(&canonical_target)
        .map_err(|_| ProbeIssue::Unavailable("无法读取本地图片内容"))?;
    Ok(LocalImageIdentity {
        bytes,
        mtime_ms,
        sha256,
    })
}

/// 按需读取本地外部图片文件头得到像素尺寸；不读整图、不写盘、不触发云端下载。
///
/// 来源或文件不可用、云端占位、符号链接、越界路径、非图片或解析失败均返回 `None`。
pub(crate) fn local_image_dimensions(root: &Path, rel: &str) -> Option<(u32, u32)> {
    let (path, meta) = validated_local_image_file(root, rel).ok()?;
    let (width, height) =
        crate::external_source::cached_image_size(&path, metadata_mtime_ms(&meta), meta.len());
    (width > 0 && height > 0).then_some((width, height))
}

fn metadata_mtime_ms(meta: &std::fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

fn metadata_is_cloud_placeholder(meta: &std::fs::Metadata) -> bool {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::fs::MetadataExt;
        windows_attributes_are_placeholder(meta.file_attributes())
    }
    #[cfg(target_os = "macos")]
    {
        use std::os::macos::fs::MetadataExt;
        macos_flags_are_placeholder(meta.st_flags())
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = meta;
        false
    }
}

#[cfg(target_os = "windows")]
const WINDOWS_CLOUD_PLACEHOLDER_ATTRIBUTES: u32 = 0x1000 | 0x40000 | 0x400000;

/// Windows：FILE_ATTRIBUTE_OFFLINE / RECALL_ON_OPEN / RECALL_ON_DATA_ACCESS。
#[cfg(target_os = "windows")]
fn windows_attributes_are_placeholder(attributes: u32) -> bool {
    attributes & WINDOWS_CLOUD_PLACEHOLDER_ATTRIBUTES != 0
}

#[cfg(target_os = "macos")]
const MACOS_SF_DATALESS: u32 = 0x4000_0000;

/// macOS：APFS 未实装（dataless）文件标志。
#[cfg(target_os = "macos")]
fn macos_flags_are_placeholder(flags: u32) -> bool {
    flags & MACOS_SF_DATALESS != 0
}

#[cfg(all(test, target_os = "windows"))]
mod tests {
    use super::*;

    #[test]
    fn windows_placeholder_attributes_are_detected_before_opening() {
        assert!(windows_attributes_are_placeholder(0x1000));
        assert!(windows_attributes_are_placeholder(0x40000));
        assert!(windows_attributes_are_placeholder(0x400000));
        assert!(!windows_attributes_are_placeholder(0x80));
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn macos_dataless_flag_is_detected_before_opening() {
        assert!(macos_flags_are_placeholder(MACOS_SF_DATALESS));
        assert!(!macos_flags_are_placeholder(0));
    }
}
