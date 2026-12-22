//! Eagle 图库（`.library`）离线只读访问核心链路。
//!
//! 目标：用户选定一个已有的 Eagle `.library` 后，在**不启动 Eagle、不连接本地服务、不联网**的
//! 前提下，只读浏览原始素材、文件夹层次与来源标签，做内存内搜索与预览定位，并把选中的原图
//! 按需交给现有 [`Backend::import`] 导入 Fullfold。
//!
//! 硬边界：
//! - **绝不写入 Eagle 库**：不创建/改写任何文件（包括索引、缓存、临时文件）；本模块只做
//!   `read_dir` / `metadata` / `symlink_metadata` / `canonicalize` / `read`。
//! - **不把 Eagle 冒充普通文件夹**：本模块独立建模 Eagle 的文件夹树、来源标签与条目，不把
//!   Eagle 路径写成 Fullfold 的 `Folder` 来源，也不写入 `external-tags.json`。
//! - **源标签不污染本地标签**：Eagle 条目的 `tags` 只停留在本模块的只读快照里；导入时只把
//!   原图路径交给现有导入接口，不携带来源标签，因此不会写入 Fullfold 条目的 `tags`。
//! - **缺失原图绝不拿缩略图代替**：[`EagleCatalog::original_path`]、[`EagleCatalog::preview`]
//!   与导入计划只接受经校验的主文件；缩略图只能通过单独的缩略图字段读取。
//! - **隐藏/受保护素材不外泄**：软删除（`isDeleted`）、点开头名称、密码文件夹及其子树、越界
//!   路径与符号链接都不进入目录、搜索、标签计数和导入，也不会在问题记录里暴露绝对路径。
//! - **不做常驻全库扫描**：只有调用方显式调用 [`EagleLibrary::load_catalog`] 时才建立一次内存
//!   快照；本模块不启动后台线程、不落盘缓存。
//!
//! 格式依据（区分实证与推测）：
//! - 实证（公开许可样本与多个公开只读解析器一致，样本 `applicationVersion` 为 `4.0.0`）：
//!   库根 `metadata.json`（递归 `folders`，节点含 `id`/`name`/`children`/`password` 等）；
//!   `images/<条目ID>.info/metadata.json`（含 `name`/`ext`/`tags`/`folders`/`isDeleted`/
//!   `width`/`height`/`modificationTime`/`mtime`/`annotation`/`url` 等）；
//!   条目目录内主文件 `<name>.<ext>` 与缩略图 `<name>_thumbnail.<扩展名>`。
//! - 保守处理（未在公开样本中逐一实证的边角情况）：仅按 `<name>.<ext>`（大小写不敏感匹配）
//!   认定主文件，不采用“取目录内最大文件”等推测性回退；条目属于多个文件夹时按数组处理并去重；
//!   密码字段非空即视为受保护文件夹并隐藏整棵子树；不承诺未经验证的 Eagle 版本兼容性。

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::api::{Backend, CoreError, ImportProgress, ImportReport, ImportSource, Result};
use crate::quiet_gallery::{is_image_ext, is_video_ext, strip_verbatim_path};
use crate::util::normalize_tags;

pub use crate::quiet_gallery::{EAGLE_IMAGES_DIR, EAGLE_METADATA_FILE};
/// 条目容器目录后缀：`images/<条目ID>.info/`。
pub const EAGLE_ITEM_INFO_SUFFIX: &str = ".info";
/// 缩略图文件名中插入在主文件名后的后缀：`<name>_thumbnail.<ext>`。
pub const EAGLE_THUMBNAIL_SUFFIX: &str = "_thumbnail";

const MAX_ROOT_METADATA_BYTES: u64 = 32 * 1024 * 1024;
const MAX_ITEM_METADATA_BYTES: u64 = 4 * 1024 * 1024;
const MAX_FOLDER_DEPTH: usize = 32;
const MAX_FOLDERS: usize = 50_000;
const MAX_NAME_BYTES: usize = 512;
const MAX_TAGS_PER_ITEM: usize = 2_000;
const DEFAULT_PAGE_LIMIT: usize = 50_000;
const PROGRESS_EVERY: usize = 64;

/// 缩略图候选扩展名优先级（与 `*_thumbnail.*` 规则配合，只认图片扩展名）。
const THUMBNAIL_EXT_PRIORITY: &[&str] = &[
    "png", "jpg", "jpeg", "webp", "avif", "gif", "bmp", "tif", "tiff", "ico", "svg",
];

/// Eagle 图库基本信息（打开时读取一次）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EagleLibraryInfo {
    /// 规范化后的库根绝对路径（已剥离 Windows verbatim 前缀）。
    pub root: PathBuf,
    /// 展示名：库目录名去掉 `.library` 后缀（没有该后缀则原样保留）。
    pub name: String,
    /// `metadata.json` 里的 `applicationVersion`（缺失时为空，不据此宣称版本兼容性）。
    pub application_version: Option<String>,
    /// 被隐藏的受密码保护文件夹节点数（不含文件夹名，避免泄露）。
    pub protected_folders: usize,
}

/// 素材原图相对 Eagle 库根的路径（`images/<id>.info/<原文件名>`，统一 `/` 分隔）。
///
/// 既有只读外部图库浏览/预览/导入管线用「仓库根 + 相对路径」定位原图；该路径只指向主文件，
/// 不指向 `_thumbnail`。
pub fn asset_rel(asset: &EagleAsset) -> String {
    format!(
        "{}/{}{}/{}",
        EAGLE_IMAGES_DIR, asset.id, EAGLE_ITEM_INFO_SUFFIX, asset.original_filename
    )
}

/// Eagle 文件夹节点（已剔除受密码保护子树）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EagleFolderNode {
    /// 文件夹 id（Eagle 条目 `folders` 数组引用它）。
    pub id: String,
    /// 文件夹显示名。
    pub name: String,
    /// 从根到当前文件夹的展示路径（`/` 分隔），例如 `animal/dog`。
    pub path: String,
    /// 子文件夹（保持库头声明顺序）。
    pub children: Vec<EagleFolderNode>,
}

/// 一条可浏览的 Eagle 素材快照（图片/视频）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EagleAsset {
    /// 条目 id（取自 `images/<id>.info` 目录名，是去重主键）。
    pub id: String,
    /// 显示名（不含扩展名）。
    pub name: String,
    /// 主文件名（`<name>.<ext>`；原图缺失时仍给出期望文件名，仅用于展示）。
    pub original_filename: String,
    /// 小写扩展名（不带点）。
    pub ext: String,
    /// 声明的像素宽（缺失为 0）。
    pub width: u32,
    /// 声明的像素高（缺失为 0）。
    pub height: u32,
    /// 可用原图的实际字节数；原图缺失/不可用时为 0。
    pub bytes: u64,
    /// 源文件修改时间（Unix 毫秒；缺失时回退入库时间）。
    pub mtime_ms: i64,
    /// Eagle 入库修改时间（`modificationTime`，Unix 毫秒）。
    pub modified_ms: i64,
    /// 来源标签（保留首个书写形式，按大小写不敏感去重；仅只读展示/搜索，不写入本地标签）。
    pub tags: Vec<String>,
    /// 所属可见文件夹 id 列表（可多值；未知/受保护文件夹 id 不在此列）。
    pub folder_ids: Vec<String>,
    /// 所属可见文件夹展示路径列表（与 `folder_ids` 对应；未归类为空）。
    pub folder_paths: Vec<String>,
    /// Eagle 备注原文（只读展示/搜索）。
    pub annotation: String,
    /// Eagle 来源链接（非空时给出）。
    pub url: Option<String>,
    /// Eagle 星级评分（0 未评分，1..=5 对应一至五星）。
    pub star: u8,
    /// 是否视频条目。
    pub is_video: bool,
    /// 主文件当前是否可用（存在、普通文件、非符号链接、位于条目目录内）。
    pub original_available: bool,
    /// 缩略图当前是否可用（仅网格预览用，绝不代替主文件）。
    pub thumbnail_available: bool,
    /// 主文件绝对路径；不可用时为 `None`。
    pub original_path: Option<PathBuf>,
    /// 缩略图绝对路径（仅 `*_thumbnail.*`）；不可用时为 `None`。
    pub thumbnail_path: Option<PathBuf>,
}

/// 一次显式加载的进度快照；回调返回 `false` 取消加载。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EagleLoadProgress {
    /// 已检查的 `images/` 子项数量。
    pub scanned: usize,
    /// 已收进快照的可见素材数。
    pub visible: usize,
    /// 已跳过的素材数（隐藏/删除/受保护/不支持/无效合计）。
    pub skipped: usize,
}

/// 加载时跳过的分类统计（不含名称，避免泄露隐藏/受保护内容）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EagleCatalogStats {
    /// 可见素材数（包含原图缺失但其他元数据有效的素材）。
    pub visible_assets: usize,
    /// 因 `isDeleted` 为真而跳过的条目数。
    pub skipped_deleted: usize,
    /// 因属于受密码保护文件夹（含子文件夹）而跳过的条目数。
    pub skipped_protected: usize,
    /// 因点开头隐藏名称而跳过的条目数。
    pub skipped_hidden: usize,
    /// 因扩展名不是 Fullfold 支持的图片/视频而跳过的条目数。
    pub skipped_unsupported: usize,
    /// 因元数据损坏、越界、符号链接等无效情况跳过的条目数。
    pub skipped_invalid: usize,
}

/// 单条加载问题记录（只含条目 id/相对定位与原因，不写绝对路径）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EagleLoadIssue {
    /// 相关条目 id（目录级问题时为空）。
    pub item_id: Option<String>,
    /// 可直接展示的问题原因。
    pub reason: String,
}

/// Eagle 搜索查询条件。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EagleSearchQuery {
    /// 空白分词、逐词同时满足；不区分大小写，匹配文件名、来源标签、文件夹展示路径、备注与来源链接。
    pub text: String,
    /// 同时满足（AND）的来源标签（不区分大小写，去空白）。
    pub tags: Vec<String>,
    /// 限定文件夹 id；`None` 表示不限。未知或受保护文件夹 id 会得到空结果。
    pub folder_id: Option<String>,
    /// 限定文件夹时是否包含其子文件夹。
    pub include_subfolders: bool,
    /// 限定扩展名（小写、不带点）；空表示不限。
    pub exts: Vec<String>,
    /// 只返回当前主文件可用的素材（预览/导入入口使用；缺失原图不参与，绝不以缩略图替代）。
    pub only_available: bool,
}

/// 外部搜索结果页。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EagleSearchPage {
    /// 当前页命中的素材（已按入库时间倒序、名称、id 稳定排序）。
    pub hits: Vec<EagleAsset>,
    /// 满足条件的命中总数。
    pub total: usize,
}

/// 来源标签及其可见素材计数（只统计可见素材，不写本地标签库）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EagleTagCount {
    /// 标签展示名（首次出现的去空白书写形式）。
    pub name: String,
    /// 使用该标签的可见素材数。
    pub count: usize,
}

/// 指定素材的预览定位结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EaglePreview {
    /// 素材快照。
    pub asset: EagleAsset,
    /// 校验可用的原图路径；缺失或不可用时 `preview()` 直接报错，绝不回退缩略图。
    pub original_path: PathBuf,
    /// 可选缩略图路径（仅网格预览用）。
    pub thumbnail_path: Option<PathBuf>,
}

/// 单条选中素材无法进入导入计划的原因。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EagleImportRejection {
    /// 请求导入的条目 id。
    pub item_id: String,
    /// 拒绝原因（可直接展示）。
    pub reason: String,
}

/// 选中导入计划：只包含经重新校验的可见原图路径，不携带来源标签。
pub struct EagleImportPlan {
    /// 交给现有 `Backend::import` 的来源（内部使用 `ImportSource::Paths`，标签为空）。
    pub sources: Vec<ImportSource>,
    /// 选中项中未能通过校验、不会进入导入的条目。
    pub rejected: Vec<EagleImportRejection>,
    /// 去重后的选中条目数。
    pub selected: usize,
}

/// 选中导入的完整结果。
pub struct EagleImportOutcome {
    /// 现有导入接口的报告（导入数、重复数、失败项）。
    pub report: ImportReport,
    /// 导入前即被拒绝的选中项（不可见、原图缺失、越界等）。
    pub rejected: Vec<EagleImportRejection>,
}

/// 已打开但尚未加载素材快照的 Eagle 图库句柄（只读）。
#[derive(Debug, Clone)]
pub struct EagleLibrary {
    info: EagleLibraryInfo,
    folders: Vec<EagleFolderNode>,
}

/// 显式加载后的内存素材快照（只读、可整体丢弃）。
#[derive(Debug, Clone)]
pub struct EagleCatalog {
    info: EagleLibraryInfo,
    folders: Vec<EagleFolderNode>,
    assets: Vec<EagleAsset>,
    search_blobs: Vec<String>,
    by_id: HashMap<String, usize>,
    stats: EagleCatalogStats,
    issues: Vec<EagleLoadIssue>,
}

#[derive(Default)]
struct ParsedFolders {
    visible: Vec<EagleFolderNode>,
    folder_paths: HashMap<String, String>,
    protected_ids: HashSet<String>,
    protected_folders: usize,
    total_folders: usize,
}

struct ItemOutcome {
    asset: EagleAsset,
}

enum SkipKind {
    Deleted,
    Protected,
    Hidden,
    Unsupported,
    Invalid,
}

enum FileProbe {
    Available(PathBuf),
    Missing,
    Symlink,
    Outside,
    Other,
}

impl EagleLibrary {
    /// 打开一个已有的 Eagle `.library` 目录（只校验库根、读取 `metadata.json`，不扫描素材）。
    ///
    /// 路径不存在、缺少 `metadata.json`/`images/` 返回明确错误；`metadata.json` 损坏或
    /// 结构非法返回 `CoreError::Corrupt`。不读写任何 Eagle 库外配置，也不启动 Eagle。
    pub fn open(root: &Path) -> Result<Self> {
        let canonical = fs::canonicalize(root).map_err(|error| {
            CoreError::NotFound(format!("Eagle 图库不可用（{}）：{error}", root.display()))
        })?;
        let canonical = strip_verbatim_path(&canonical);
        let root_meta = fs::symlink_metadata(&canonical)?;
        if !root_meta.is_dir() || root_meta.file_type().is_symlink() {
            return Err(CoreError::NotFound(format!(
                "Eagle 图库不是文件夹：{}",
                canonical.display()
            )));
        }

        let images_dir = canonical.join(EAGLE_IMAGES_DIR);
        let images_meta = fs::symlink_metadata(&images_dir).map_err(|_| {
            CoreError::NotFound("不是有效的 Eagle 图库：缺少 images 目录".to_string())
        })?;
        if images_meta.file_type().is_symlink() || !images_meta.is_dir() {
            return Err(CoreError::Corrupt(
                "Eagle images 不是普通目录（可能是符号链接）".to_string(),
            ));
        }

        let (application_version, parsed_folders) = read_root_metadata(&canonical)?;
        let name = canonical
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .map(|name| {
                let lower = name.to_ascii_lowercase();
                if lower.ends_with(".library") && name.len() > ".library".len() {
                    name[..name.len() - ".library".len()].to_string()
                } else {
                    name
                }
            })
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "Eagle".to_string());

        Ok(Self {
            info: EagleLibraryInfo {
                root: canonical,
                name,
                application_version,
                protected_folders: parsed_folders.protected_folders,
            },
            folders: parsed_folders.visible,
        })
    }

    /// 图库基本信息。
    pub fn info(&self) -> &EagleLibraryInfo {
        &self.info
    }

    /// 复核一个相对路径（`images/<id>.info/<主文件名>`）是否对应当前库中**可见素材的
    /// 当前合法普通主文件**，并返回实时校验后的原图绝对路径。
    ///
    /// 复用并集中已有校验：条目目录/文件名安全、符号链接与越界拒绝、删除/隐藏/受保护
    /// 文件夹不可见、原图缺失或非普通文件拒绝；永远不匹配 `_thumbnail` 或替代文件。
    /// 供桌面端预览/导入在最终读取点复核使用，不写任何文件。
    pub fn validate_original_rel(&self, rel: &str) -> Result<PathBuf> {
        let mut parts = rel.split('/');
        let (Some(images_dir), Some(item_dir_name), Some(filename), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(CoreError::NotFound("Eagle 原图路径非法".to_string()));
        };
        if images_dir != EAGLE_IMAGES_DIR
            || filename.is_empty()
            || !is_safe_component(filename)
        {
            return Err(CoreError::NotFound("Eagle 原图路径非法".to_string()));
        }
        let Some(id) = item_dir_name.strip_suffix(EAGLE_ITEM_INFO_SUFFIX) else {
            return Err(CoreError::NotFound("Eagle 原图路径非法".to_string()));
        };
        if !is_safe_item_id(id) {
            return Err(CoreError::NotFound("Eagle 原图路径非法".to_string()));
        }
        let item_dir = ensure_item_dir(&self.info.root, id)?;
        // 每次复核都重读库根元数据：同一句柄打开后新增的受保护文件夹立即生效。
        let (_, parsed_folders) = read_root_metadata(&self.info.root)?;
        let outcome = read_item(
            &item_dir,
            id,
            &parsed_folders.protected_ids,
            &parsed_folders.folder_paths,
        )
        .map_err(|_| CoreError::NotFound("Eagle 素材不可见或原图不可用".to_string()))?;
        let asset = outcome.asset;
        if asset.original_filename != filename {
            return Err(CoreError::NotFound(
                "Eagle 路径未指向当前合法主文件".to_string(),
            ));
        }
        asset
            .original_path
            .ok_or_else(|| CoreError::NotFound("Eagle 原图缺失或不可用".to_string()))
    }

    /// 可见文件夹树（受密码保护子树已剔除；反映打开时的状态，最新状态请重新 `load_catalog`）。
    pub fn folders(&self) -> &[EagleFolderNode] {
        &self.folders
    }

    /// 显式加载一次素材快照（只遍历 `images/*.info/metadata.json` 与文件元数据，不读原图字节）。
    ///
    /// 这是本模块唯一的全库遍历入口，不会常驻轮询；重复调用会重新读取当前磁盘状态。
    pub fn load_catalog(&self) -> Result<EagleCatalog> {
        self.load_catalog_with_progress(|_| true)
    }

    /// 带进度回调与取消的显式加载；回调返回 `false` 时返回 `CoreError::Canceled` 且不产生快照。
    pub fn load_catalog_with_progress(
        &self,
        mut report: impl FnMut(&EagleLoadProgress) -> bool,
    ) -> Result<EagleCatalog> {
        let mut progress = EagleLoadProgress::default();
        if !report(&progress) {
            return Err(CoreError::Canceled);
        }

        let root_meta = fs::symlink_metadata(&self.info.root)
            .map_err(|_| CoreError::NotFound("Eagle 图库离线或不可用".to_string()))?;
        if !root_meta.is_dir() || root_meta.file_type().is_symlink() {
            return Err(CoreError::NotFound("Eagle 图库离线或不可用".to_string()));
        }
        let images_dir = self.info.root.join(EAGLE_IMAGES_DIR);
        let images_meta = fs::symlink_metadata(&images_dir)
            .map_err(|_| CoreError::NotFound("Eagle 图库缺少 images 目录或已离线".to_string()))?;
        if images_meta.file_type().is_symlink() || !images_meta.is_dir() {
            return Err(CoreError::NotFound(
                "Eagle images 目录不可用或不是普通目录".to_string(),
            ));
        }
        let images_canonical = strip_verbatim_path(
            &fs::canonicalize(&images_dir)
                .map_err(|_| CoreError::NotFound("Eagle images 目录不可用".to_string()))?,
        );
        if !images_canonical.starts_with(&self.info.root) {
            return Err(CoreError::Corrupt(
                "Eagle images 目录越出库根，已拒绝".to_string(),
            ));
        }
        // 重读库根元数据而不是沿用打开时的快照：期间新增的受保护文件夹不得泄漏。
        let (_, parsed_folders) = read_root_metadata(&self.info.root)?;

        let mut stats = EagleCatalogStats::default();
        let mut issues: Vec<EagleLoadIssue> = Vec::new();
        let mut assets: Vec<EagleAsset> = Vec::new();

        let entries = fs::read_dir(&images_canonical).map_err(|error| {
            CoreError::Io(std::io::Error::new(
                error.kind(),
                format!("Eagle images 目录不可读：{error}"),
            ))
        })?;
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    issues.push(EagleLoadIssue {
                        item_id: None,
                        reason: format!("读取 images 目录项失败：{}", error.kind()),
                    });
                    stats.skipped_invalid += 1;
                    continue;
                }
            };
            progress.scanned += 1;
            if progress.scanned % PROGRESS_EVERY == 0 && !report(&progress) {
                return Err(CoreError::Canceled);
            }

            let file_name = match entry.file_name().into_string() {
                Ok(name) => name,
                Err(_) => {
                    stats.skipped_invalid += 1;
                    issues.push(EagleLoadIssue {
                        item_id: None,
                        reason: "images 下存在非 UTF-8 名称，已跳过".to_string(),
                    });
                    continue;
                }
            };
            let Some(id) = file_name.strip_suffix(EAGLE_ITEM_INFO_SUFFIX) else {
                continue;
            };
            let file_type = match entry.file_type() {
                Ok(file_type) => file_type,
                Err(error) => {
                    stats.skipped_invalid += 1;
                    issues.push(EagleLoadIssue {
                        item_id: if id.is_empty() {
                            None
                        } else {
                            Some(id.to_string())
                        },
                        reason: format!("无法识别条目目录类型：{}", error.kind()),
                    });
                    continue;
                }
            };
            if file_type.is_symlink() {
                stats.skipped_invalid += 1;
                issues.push(EagleLoadIssue {
                    item_id: if id.is_empty() {
                        None
                    } else {
                        Some(id.to_string())
                    },
                    reason: "条目目录是符号链接，已拒绝".to_string(),
                });
                continue;
            }
            if !file_type.is_dir() {
                // images/ 下可能有普通文件，直接忽略，不当作条目。
                continue;
            }
            if id.starts_with('.') || file_name.starts_with('.') {
                stats.skipped_hidden += 1;
                continue;
            }
            if !is_safe_item_id(id) {
                stats.skipped_invalid += 1;
                issues.push(EagleLoadIssue {
                    item_id: Some(id.to_string()),
                    reason: "条目 id 含非法字符，已拒绝".to_string(),
                });
                continue;
            }

            let item_dir = images_canonical.join(&file_name);
            let item_canonical = match fs::canonicalize(&item_dir) {
                Ok(path) => strip_verbatim_path(&path),
                Err(error) => {
                    stats.skipped_invalid += 1;
                    issues.push(EagleLoadIssue {
                        item_id: Some(id.to_string()),
                        reason: format!("条目目录不可读：{}", error.kind()),
                    });
                    continue;
                }
            };
            if !item_canonical.starts_with(&images_canonical) {
                stats.skipped_invalid += 1;
                issues.push(EagleLoadIssue {
                    item_id: Some(id.to_string()),
                    reason: "条目目录越出 images 目录，已拒绝".to_string(),
                });
                continue;
            }

            match read_item(
                &item_canonical,
                id,
                &parsed_folders.protected_ids,
                &parsed_folders.folder_paths,
            ) {
                Ok(ItemOutcome { asset }) => {
                    assets.push(asset);
                    stats.visible_assets += 1;
                }
                Err(SkipKind::Deleted) => stats.skipped_deleted += 1,
                Err(SkipKind::Protected) => stats.skipped_protected += 1,
                Err(SkipKind::Hidden) => stats.skipped_hidden += 1,
                Err(SkipKind::Unsupported) => stats.skipped_unsupported += 1,
                Err(SkipKind::Invalid) => {
                    stats.skipped_invalid += 1;
                    issues.push(EagleLoadIssue {
                        item_id: Some(id.to_string()),
                        reason: "条目元数据损坏、越界或含符号链接，已跳过".to_string(),
                    });
                }
            }
        }

        assets.sort_by(|a, b| {
            b.modified_ms
                .cmp(&a.modified_ms)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                .then_with(|| a.id.cmp(&b.id))
        });
        let mut by_id = HashMap::with_capacity(assets.len());
        let mut search_blobs = Vec::with_capacity(assets.len());
        for (index, asset) in assets.iter().enumerate() {
            by_id.insert(asset.id.clone(), index);
            search_blobs.push(search_blob(asset));
        }
        progress.visible = assets.len();
        progress.skipped = stats.skipped_deleted
            + stats.skipped_protected
            + stats.skipped_hidden
            + stats.skipped_unsupported
            + stats.skipped_invalid;
        if !report(&progress) {
            return Err(CoreError::Canceled);
        }

        Ok(EagleCatalog {
            info: EagleLibraryInfo {
                protected_folders: parsed_folders.protected_folders,
                ..self.info.clone()
            },
            folders: parsed_folders.visible,
            assets,
            search_blobs,
            by_id,
            stats,
            issues,
        })
    }
}

impl EagleCatalog {
    /// 图库基本信息。
    pub fn info(&self) -> &EagleLibraryInfo {
        &self.info
    }

    /// 可见文件夹树（受密码保护子树已剔除）。
    pub fn folders(&self) -> &[EagleFolderNode] {
        &self.folders
    }

    /// 全部可见素材（已稳定排序）。
    pub fn assets(&self) -> &[EagleAsset] {
        &self.assets
    }

    /// 按条目 id 查找可见素材；隐藏/删除/受保护/无效条目均返回 `None`。
    pub fn asset(&self, id: &str) -> Option<&EagleAsset> {
        self.by_id.get(id).and_then(|index| self.assets.get(*index))
    }

    /// 按文件夹 id 查找可见文件夹节点。
    pub fn folder(&self, id: &str) -> Option<&EagleFolderNode> {
        find_folder(&self.folders, id)
    }

    /// 加载统计。
    pub fn stats(&self) -> EagleCatalogStats {
        self.stats
    }

    /// 加载时发现的问题（损坏/越界/符号链接等；不含隐藏或受保护内容名称）。
    pub fn issues(&self) -> &[EagleLoadIssue] {
        &self.issues
    }

    /// 映射为既有外部图库浏览模型（`QuietGallery`）：仅收原图可用素材，缺失原图不进入浏览，
    /// 避免缩略图或失效路径被当成原图；来源标签/文件夹只放在只读字段里，不写入本地标签。
    pub fn browse_gallery(&self) -> crate::quiet_gallery::QuietGallery {
        let images: Vec<crate::quiet_gallery::QuietImage> = self
            .assets
            .iter()
            .filter(|asset| {
                asset.original_available
                    && asset
                        .original_path
                        .as_ref()
                        .is_some_and(|path| path.is_file())
            })
            .map(|asset| crate::quiet_gallery::QuietImage {
                rel: asset_rel(asset),
                name: asset.original_filename.clone(),
                mtime: asset.mtime_ms,
                size: asset.bytes,
                width: asset.width,
                height: asset.height,
                is_video: asset.is_video,
                is_screenshot: false,
                is_live_photo: false,
                duration_ms: 0,
                favorite: false,
                source_id: String::new(),
                source_tags: asset.tags.clone(),
                source_folder: asset.folder_paths.join(" / "),
            })
            .collect();
        crate::quiet_gallery::QuietGallery {
            total_images: images.len(),
            groups: Vec::new(),
            uncategorized: images,
            docs_total: 0,
        }
    }

    /// 汇总可见素材的来源标签计数（不读本地标签库、不写任何文件）。
    pub fn tag_counts(&self) -> Vec<EagleTagCount> {
        let mut display: HashMap<String, String> = HashMap::new();
        let mut counts: HashMap<String, usize> = HashMap::new();
        for asset in &self.assets {
            let mut seen_here: HashSet<String> = HashSet::new();
            for tag in &asset.tags {
                let key = tag.to_lowercase();
                if !seen_here.insert(key.clone()) {
                    continue;
                }
                display.entry(key.clone()).or_insert_with(|| tag.clone());
                *counts.entry(key).or_insert(0) += 1;
            }
        }
        let mut out: Vec<EagleTagCount> = counts
            .into_iter()
            .map(|(key, count)| EagleTagCount {
                name: display.remove(&key).unwrap_or_else(|| key.clone()),
                count,
            })
            .collect();
        out.sort_by(|a, b| {
            b.count
                .cmp(&a.count)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                .then_with(|| a.name.cmp(&b.name))
        });
        out
    }

    /// 内存内只读搜索；不触盘、不联网、不写索引。
    ///
    /// `limit == 0` 时使用默认上限 50,000 条；分页总数始终为完整命中数。
    pub fn search(&self, query: &EagleSearchQuery, offset: usize, limit: usize) -> EagleSearchPage {
        let folder_filter: Option<HashSet<String>> = match &query.folder_id {
            None => None,
            Some(folder_id) => match find_folder(&self.folders, folder_id) {
                Some(node) => {
                    let mut set = HashSet::new();
                    if query.include_subfolders {
                        collect_folder_ids(node, &mut set);
                    } else {
                        set.insert(node.id.clone());
                    }
                    Some(set)
                }
                // 未知/受保护/隐藏文件夹 id：结果必须为空，绝不退化成不限。
                None => return EagleSearchPage::default(),
            },
        };
        let wanted_tags = normalize_tags(&query.tags);
        let exts: Vec<String> = query
            .exts
            .iter()
            .map(|ext| ext.trim().trim_start_matches('.').to_lowercase())
            .filter(|ext| !ext.is_empty())
            .collect();
        let tokens: Vec<String> = query
            .text
            .trim()
            .to_lowercase()
            .split_whitespace()
            .map(str::to_string)
            .collect();

        let limit = if limit == 0 {
            DEFAULT_PAGE_LIMIT
        } else {
            limit
        };
        let mut total = 0usize;
        let mut hits = Vec::new();
        for (index, asset) in self.assets.iter().enumerate() {
            if let Some(allowed) = &folder_filter
                && !asset.folder_ids.iter().any(|id| allowed.contains(id))
            {
                continue;
            }
            if query.only_available && !asset.original_available {
                continue;
            }
            if !exts.is_empty() && !exts.iter().any(|ext| ext == &asset.ext) {
                continue;
            }
            if !wanted_tags.is_empty() {
                let asset_tags = normalize_tags(&asset.tags);
                if !wanted_tags.iter().all(|tag| asset_tags.contains(tag)) {
                    continue;
                }
            }
            if !tokens.is_empty() {
                let blob = &self.search_blobs[index];
                if !tokens.iter().all(|token| blob.contains(token)) {
                    continue;
                }
            }
            if total >= offset && hits.len() < limit {
                hits.push(asset.clone());
            }
            total += 1;
        }
        EagleSearchPage { hits, total }
    }

    /// 按文件夹浏览可见素材；`include_subfolders` 为真时包含后代文件夹。
    pub fn assets_in_folder(&self, folder_id: &str, include_subfolders: bool) -> Vec<EagleAsset> {
        self.search(
            &EagleSearchQuery {
                folder_id: Some(folder_id.to_string()),
                include_subfolders,
                ..Default::default()
            },
            0,
            0,
        )
        .hits
    }

    /// 解析某条可见素材的**当前**主文件路径并重新校验边界。
    ///
    /// 原图缺失、不可读、是符号链接或越出条目目录时返回错误；任何情况下都不会返回缩略图。
    pub fn original_path(&self, id: &str) -> Result<PathBuf> {
        let asset = self
            .asset(id)
            .ok_or_else(|| CoreError::NotFound(format!("Eagle 素材不存在或不可见：{id}")))?;
        if asset
            .original_filename
            .eq_ignore_ascii_case(EAGLE_METADATA_FILE)
        {
            return Err(CoreError::NotFound("Eagle 原图缺失或不可用".to_string()));
        }
        let item_dir = ensure_item_dir(&self.info.root, id)?;
        match probe_regular_file(&item_dir, &asset.original_filename) {
            FileProbe::Available(path) => Ok(path),
            FileProbe::Symlink | FileProbe::Outside => Err(CoreError::NotFound(
                "Eagle 原图不可用（符号链接或越界），已拒绝".to_string(),
            )),
            FileProbe::Missing | FileProbe::Other => {
                Err(CoreError::NotFound("Eagle 原图缺失或不可读".to_string()))
            }
        }
    }

    /// 解析某条可见素材的当前缩略图路径；仅认 `*_thumbnail.*` 且重新校验边界。
    ///
    /// 缩略图缺失、是符号链接或越界时返回 `Ok(None)`；条目目录离线/不可用时返回错误。
    pub fn thumbnail_path(&self, id: &str) -> Result<Option<PathBuf>> {
        let asset = self
            .asset(id)
            .ok_or_else(|| CoreError::NotFound(format!("Eagle 素材不存在或不可见：{id}")))?;
        let item_dir = ensure_item_dir(&self.info.root, id)?;
        let Some(stored) = asset.thumbnail_path.as_ref() else {
            return Ok(None);
        };
        let Some(filename) = stored.file_name().and_then(|name| name.to_str()) else {
            return Ok(None);
        };
        let expected_prefix = format!("{}{}.", asset.name.to_lowercase(), EAGLE_THUMBNAIL_SUFFIX);
        if !filename.to_lowercase().starts_with(&expected_prefix) {
            return Ok(None);
        }
        match probe_regular_file(&item_dir, filename) {
            FileProbe::Available(path) => Ok(Some(path)),
            _ => Ok(None),
        }
    }

    /// 预览指定素材：返回经重新校验的原图路径与可选缩略图路径。
    ///
    /// 原图缺失或不可用时直接返回错误（即使缩略图存在），绝不拿缩略图代替原图。
    pub fn preview(&self, id: &str) -> Result<EaglePreview> {
        let asset = self
            .asset(id)
            .cloned()
            .ok_or_else(|| CoreError::NotFound(format!("Eagle 素材不存在或不可见：{id}")))?;
        let original_path = self.original_path(id)?;
        let thumbnail_path = self.thumbnail_path(id).ok().flatten();
        Ok(EaglePreview {
            asset,
            original_path,
            thumbnail_path,
        })
    }

    /// 为选中的条目构造导入计划：只接受可见且当前校验通过的原图，去重选中 id，不携带来源标签。
    pub fn import_plan(&self, ids: &[String]) -> EagleImportPlan {
        let mut seen: HashSet<&str> = HashSet::new();
        let mut paths: Vec<PathBuf> = Vec::new();
        let mut rejected: Vec<EagleImportRejection> = Vec::new();
        for id in ids {
            if !seen.insert(id.as_str()) {
                continue;
            }
            match self.original_path(id) {
                Ok(path) => paths.push(path),
                Err(error) => rejected.push(EagleImportRejection {
                    item_id: id.clone(),
                    reason: error.to_string(),
                }),
            }
        }
        let sources = if paths.is_empty() {
            Vec::new()
        } else {
            vec![ImportSource::Paths(paths)]
        };
        EagleImportPlan {
            sources,
            rejected,
            selected: seen.len(),
        }
    }

    /// 把选中条目按原图导入 Fullfold：走现有导入接口、内容去重、失败不中断整批。
    ///
    /// - 不携带 Eagle 来源标签，不写 `external-tags.json`，不修改 Eagle 库任何文件。
    /// - 导入前逐条重新校验可见性与原图路径；缺失原图/缩略图不会进入导入。
    /// - `cancel` 给出时走 [`Backend::import_cancelable`]，否则走 [`Backend::import`]。
    pub fn import_selected(
        &self,
        backend: &dyn Backend,
        ids: &[String],
        cancel: Option<&std::sync::atomic::AtomicBool>,
        progress: &mut dyn FnMut(ImportProgress),
    ) -> Result<EagleImportOutcome> {
        let plan = self.import_plan(ids);
        let report = if plan.sources.is_empty() {
            ImportReport::default()
        } else if let Some(flag) = cancel {
            backend.import_cancelable(plan.sources, flag, progress)?
        } else {
            backend.import(plan.sources, progress)?
        };
        Ok(EagleImportOutcome {
            report,
            rejected: plan.rejected,
        })
    }

}

/// 校验并规范化 Eagle 条目目录（库根、images 与条目目录均拒绝符号链接/越界）。
fn ensure_item_dir(root: &Path, id: &str) -> Result<PathBuf> {
    if !is_safe_item_id(id) {
        return Err(CoreError::NotFound("Eagle 条目 id 非法".to_string()));
    }
    let root_meta = fs::symlink_metadata(root)
        .map_err(|_| CoreError::NotFound("Eagle 图库离线或不可用".to_string()))?;
    if !root_meta.is_dir() || root_meta.file_type().is_symlink() {
        return Err(CoreError::NotFound("Eagle 图库离线或不可用".to_string()));
    }
    let images_dir = root.join(EAGLE_IMAGES_DIR);
    let images_meta = fs::symlink_metadata(&images_dir)
        .map_err(|_| CoreError::NotFound("Eagle images 目录不可用或已离线".to_string()))?;
    if images_meta.file_type().is_symlink() || !images_meta.is_dir() {
        return Err(CoreError::NotFound(
            "Eagle images 目录不可用或不是普通目录".to_string(),
        ));
    }
    let images_canonical = strip_verbatim_path(
        &fs::canonicalize(&images_dir)
            .map_err(|_| CoreError::NotFound("Eagle images 目录不可用".to_string()))?,
    );
    if !images_canonical.starts_with(root) {
        return Err(CoreError::NotFound(
            "Eagle images 目录越出库根，已拒绝".to_string(),
        ));
    }
    let item_dir = images_canonical.join(format!("{id}{EAGLE_ITEM_INFO_SUFFIX}"));
    let item_meta = fs::symlink_metadata(&item_dir)
        .map_err(|_| CoreError::NotFound("Eagle 条目目录缺失或已离线".to_string()))?;
    if item_meta.file_type().is_symlink() || !item_meta.is_dir() {
        return Err(CoreError::NotFound(
            "Eagle 条目目录不可用（符号链接或非目录）".to_string(),
        ));
    }
    let item_canonical = strip_verbatim_path(
        &fs::canonicalize(&item_dir)
            .map_err(|_| CoreError::NotFound("Eagle 条目目录不可用".to_string()))?,
    );
    if !item_canonical.starts_with(&images_canonical) || item_canonical == images_canonical {
        return Err(CoreError::NotFound(
            "Eagle 条目目录越出 images 目录，已拒绝".to_string(),
        ));
    }
    Ok(item_canonical)
}

/// 读取并解析库根 `metadata.json`（拒绝符号链接/非普通文件与超限，打开与重读共用）。
fn read_root_metadata(root: &Path) -> Result<(Option<String>, ParsedFolders)> {
    let metadata_path = root.join(EAGLE_METADATA_FILE);
    let metadata_meta = fs::symlink_metadata(&metadata_path).map_err(|_| {
        CoreError::NotFound("不是有效的 Eagle 图库：缺少 metadata.json".to_string())
    })?;
    if metadata_meta.file_type().is_symlink() {
        return Err(CoreError::Corrupt(
            "Eagle metadata.json 是符号链接，已拒绝".to_string(),
        ));
    }
    if !metadata_meta.file_type().is_file() {
        return Err(CoreError::Corrupt(
            "Eagle metadata.json 不是普通文件".to_string(),
        ));
    }
    let metadata_bytes = read_limited(
        &metadata_path,
        MAX_ROOT_METADATA_BYTES,
        "Eagle metadata.json",
    )?;
    parse_root_metadata(&metadata_bytes)
}

fn parse_root_metadata(bytes: &[u8]) -> Result<(Option<String>, ParsedFolders)> {
    let value: Value = serde_json::from_slice(bytes)
        .map_err(|error| CoreError::Corrupt(format!("Eagle metadata.json 无法解析：{error}")))?;
    let object = value
        .as_object()
        .ok_or_else(|| CoreError::Corrupt("Eagle metadata.json 顶层不是 JSON 对象".to_string()))?;
    let application_version = object
        .get("applicationVersion")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|version| !version.is_empty())
        .map(ToOwned::to_owned);
    let folders_value = object.get("folders");
    let folder_items: &[Value] = match folders_value {
        None | Some(Value::Null) => &[],
        Some(Value::Array(items)) => items.as_slice(),
        Some(_) => {
            return Err(CoreError::Corrupt(
                "Eagle metadata.json 的 folders 不是数组".to_string(),
            ));
        }
    };
    let mut parsed = ParsedFolders::default();
    parsed.visible = parse_folder_nodes(folder_items, "", 0, false, &mut parsed)?;
    Ok((application_version, parsed))
}

fn parse_folder_nodes(
    values: &[Value],
    parent_path: &str,
    depth: usize,
    ancestor_protected: bool,
    parsed: &mut ParsedFolders,
) -> Result<Vec<EagleFolderNode>> {
    if depth > MAX_FOLDER_DEPTH {
        return Err(CoreError::Corrupt(
            "Eagle metadata.json 的文件夹嵌套过深".to_string(),
        ));
    }
    let mut visible = Vec::new();
    for value in values {
        parsed.total_folders += 1;
        if parsed.total_folders > MAX_FOLDERS {
            return Err(CoreError::Corrupt(
                "Eagle metadata.json 的文件夹数量超过安全上限".to_string(),
            ));
        }
        let object = value.as_object().ok_or_else(|| {
            CoreError::Corrupt("Eagle metadata.json 的文件夹节点格式损坏".to_string())
        })?;
        let id = object
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .ok_or_else(|| CoreError::Corrupt("Eagle metadata.json 的文件夹缺少 id".to_string()))?;
        let raw_name = object
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        let name = if raw_name.is_empty() { id } else { raw_name };
        let path = if parent_path.is_empty() {
            name.to_string()
        } else {
            format!("{parent_path}/{name}")
        };
        let children_values: &[Value] = match object.get("children") {
            None | Some(Value::Null) => &[],
            Some(Value::Array(items)) => items.as_slice(),
            Some(_) => {
                return Err(CoreError::Corrupt(
                    "Eagle metadata.json 的文件夹 children 不是数组".to_string(),
                ));
            }
        };
        let protected = ancestor_protected || folder_password_protected(object.get("password"));
        if protected {
            parsed.protected_ids.insert(id.to_string());
            parsed.protected_folders += 1;
        } else {
            parsed.folder_paths.insert(id.to_string(), path.clone());
        }
        let children = parse_folder_nodes(children_values, &path, depth + 1, protected, parsed)?;
        if !protected {
            visible.push(EagleFolderNode {
                id: id.to_string(),
                name: name.to_string(),
                path,
                children,
            });
        }
    }
    Ok(visible)
}

fn folder_password_protected(password: Option<&Value>) -> bool {
    match password {
        None | Some(Value::Null) => false,
        Some(Value::String(text)) => !text.trim().is_empty(),
        Some(Value::Bool(flag)) => *flag,
        Some(Value::Number(number)) => number.as_f64().map(|v| v != 0.0).unwrap_or(true),
        Some(Value::Array(items)) => !items.is_empty(),
        Some(Value::Object(map)) => !map.is_empty(),
    }
}

fn read_item(
    item_dir: &Path,
    id: &str,
    protected_ids: &HashSet<String>,
    folder_paths: &HashMap<String, String>,
) -> std::result::Result<ItemOutcome, SkipKind> {
    let metadata_path = item_dir.join(EAGLE_METADATA_FILE);
    let metadata_meta = fs::symlink_metadata(&metadata_path).map_err(|_| SkipKind::Invalid)?;
    if metadata_meta.file_type().is_symlink() || !metadata_meta.file_type().is_file() {
        return Err(SkipKind::Invalid);
    }
    let metadata_canonical = fs::canonicalize(&metadata_path).map_err(|_| SkipKind::Invalid)?;
    let metadata_canonical = strip_verbatim_path(&metadata_canonical);
    if !metadata_canonical.starts_with(item_dir) {
        return Err(SkipKind::Invalid);
    }
    let bytes = read_limited(
        &metadata_path,
        MAX_ITEM_METADATA_BYTES,
        "Eagle 条目 metadata.json",
    )
    .map_err(|_| SkipKind::Invalid)?;
    let value: Value = serde_json::from_slice(&bytes).map_err(|_| SkipKind::Invalid)?;
    let object = value.as_object().ok_or(SkipKind::Invalid)?;

    if flag_is_truthy(object.get("isDeleted")) {
        return Err(SkipKind::Deleted);
    }
    let name = object.get("name").and_then(Value::as_str).unwrap_or("");
    if is_hidden_name(name) {
        return Err(SkipKind::Hidden);
    }
    if !is_safe_component(name) {
        return Err(SkipKind::Invalid);
    }
    let folders = parse_string_list(object.get("folders"));
    if folders.iter().any(|folder| protected_ids.contains(folder)) {
        return Err(SkipKind::Protected);
    }
    let ext_raw = object
        .get("ext")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .trim_start_matches('.')
        .to_ascii_lowercase();
    if ext_raw.is_empty() {
        return Err(SkipKind::Unsupported);
    }
    if ext_raw.len() > 16 || !ext_raw.chars().all(|ch| ch.is_ascii_alphanumeric()) {
        return Err(SkipKind::Invalid);
    }
    let is_video = is_video_ext(&ext_raw);
    if !is_image_ext(&ext_raw) && !is_video {
        return Err(SkipKind::Unsupported);
    }

    let entries = fs::read_dir(item_dir).map_err(|_| SkipKind::Invalid)?;
    let mut regular_files: Vec<String> = Vec::new();
    let mut symlink_files: Vec<String> = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|_| SkipKind::Invalid)?;
        let Some(file_name) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        let file_type = entry.file_type().map_err(|_| SkipKind::Invalid)?;
        if file_type.is_symlink() {
            symlink_files.push(file_name);
        } else if file_type.is_file() {
            regular_files.push(file_name);
        }
    }
    regular_files.sort();
    symlink_files.sort();

    let expected_filename = format!("{name}.{ext_raw}");
    if expected_filename.eq_ignore_ascii_case(EAGLE_METADATA_FILE) {
        return Err(SkipKind::Invalid);
    }
    let expected_lower = expected_filename.to_lowercase();
    let mut matches: Vec<String> = regular_files
        .iter()
        .filter(|candidate| candidate.to_lowercase() == expected_lower)
        .cloned()
        .collect();
    if let Some(position) = matches
        .iter()
        .position(|candidate| candidate == &expected_filename)
    {
        let exact = matches.remove(position);
        matches.insert(0, exact);
    }
    let original_entry = matches.into_iter().next();
    if original_entry.is_none()
        && symlink_files
            .iter()
            .any(|candidate| candidate.to_lowercase() == expected_lower)
    {
        // 原图位置被符号链接占据：拒绝整条素材，不读取链接目标。
        return Err(SkipKind::Invalid);
    }

    let (original_filename, original_path) = match original_entry {
        Some(file_name) => match probe_regular_file(item_dir, &file_name) {
            FileProbe::Available(path) => (file_name, Some(path)),
            FileProbe::Symlink | FileProbe::Outside => return Err(SkipKind::Invalid),
            FileProbe::Missing | FileProbe::Other => (file_name, None),
        },
        None => (expected_filename.clone(), None),
    };

    // 只认以 `<name>_thumbnail.` 开头的图片文件；符号链接/越界候选一律忽略。
    let thumb_prefix = format!("{}{}.", name.to_lowercase(), EAGLE_THUMBNAIL_SUFFIX);
    let mut thumb_candidates: Vec<(usize, String, String)> = regular_files
        .iter()
        .filter_map(|candidate| {
            let lower = candidate.to_lowercase();
            if !lower.starts_with(&thumb_prefix) {
                return None;
            }
            let ext = lower.rsplit_once('.').map(|(_, ext)| ext).unwrap_or("");
            if !is_image_ext(ext) {
                return None;
            }
            let priority = THUMBNAIL_EXT_PRIORITY
                .iter()
                .position(|item| *item == ext)
                .unwrap_or(THUMBNAIL_EXT_PRIORITY.len());
            Some((priority, lower, candidate.clone()))
        })
        .collect();
    thumb_candidates.sort();
    let mut thumbnail_path: Option<PathBuf> = None;
    for (_, _, candidate) in thumb_candidates {
        if let FileProbe::Available(path) = probe_regular_file(item_dir, &candidate) {
            thumbnail_path = Some(path);
            break;
        }
    }

    let mut folder_ids: Vec<String> = Vec::new();
    let mut visible_folder_paths: Vec<String> = Vec::new();
    for folder_id in folders {
        if folder_ids.contains(&folder_id) {
            continue;
        }
        if let Some(path) = folder_paths.get(&folder_id) {
            folder_ids.push(folder_id);
            visible_folder_paths.push(path.clone());
        }
    }

    let modified_fs = original_path
        .as_ref()
        .or(thumbnail_path.as_ref())
        .and_then(|path| fs::metadata(path).ok())
        .and_then(|meta| meta.modified().ok())
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0);
    let modified_ms = object
        .get("modificationTime")
        .and_then(Value::as_i64)
        .filter(|value| *value > 0)
        .unwrap_or(modified_fs);
    let mtime_ms = object
        .get("mtime")
        .and_then(Value::as_i64)
        .filter(|value| *value > 0)
        .unwrap_or(modified_ms);
    let bytes = original_path
        .as_ref()
        .and_then(|path| fs::metadata(path).ok())
        .map(|meta| meta.len())
        .unwrap_or(0);

    Ok(ItemOutcome {
        asset: EagleAsset {
            id: id.to_string(),
            name: name.to_string(),
            original_filename,
            ext: ext_raw,
            width: u32_field(object, "width"),
            height: u32_field(object, "height"),
            bytes,
            mtime_ms,
            modified_ms,
            tags: parse_tags(object.get("tags")),
            folder_ids,
            folder_paths: visible_folder_paths,
            annotation: object
                .get("annotation")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            url: object
                .get("url")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|url| !url.is_empty())
                .map(ToOwned::to_owned),
            star: u32_field(object, "star").min(5) as u8,
            is_video,
            original_available: original_path.is_some(),
            thumbnail_available: thumbnail_path.is_some(),
            original_path,
            thumbnail_path,
        },
    })
}

fn parse_string_list(value: Option<&Value>) -> Vec<String> {
    let Some(Value::Array(items)) = value else {
        return Vec::new();
    };
    let mut out: Vec<String> = Vec::new();
    for item in items {
        let Some(text) = item.as_str() else {
            continue;
        };
        let text = text.trim();
        if !text.is_empty() && !out.iter().any(|existing| existing == text) {
            out.push(text.to_string());
        }
    }
    out
}

fn parse_tags(value: Option<&Value>) -> Vec<String> {
    let Some(Value::Array(items)) = value else {
        return Vec::new();
    };
    let mut seen: HashSet<String> = HashSet::new();
    let mut out: Vec<String> = Vec::new();
    for item in items {
        let Some(raw) = item.as_str() else {
            continue;
        };
        let tag = raw.trim();
        if tag.is_empty() {
            continue;
        }
        if seen.insert(tag.to_lowercase()) {
            out.push(tag.to_string());
            if out.len() >= MAX_TAGS_PER_ITEM {
                break;
            }
        }
    }
    out
}

fn flag_is_truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(flag)) => *flag,
        Some(Value::Number(number)) => number.as_f64().map(|v| v != 0.0).unwrap_or(false),
        Some(Value::String(text)) => matches!(
            text.trim().to_ascii_lowercase().as_str(),
            "true" | "1" | "yes"
        ),
        _ => false,
    }
}

fn u32_field(object: &serde_json::Map<String, Value>, key: &str) -> u32 {
    match object.get(key) {
        Some(Value::Number(number)) => number
            .as_u64()
            .map(|value| value.min(u32::MAX as u64) as u32)
            .or_else(|| {
                number
                    .as_f64()
                    .filter(|value| value.is_finite() && *value > 0.0)
                    .map(|value| value.min(u32::MAX as f64) as u32)
            })
            .unwrap_or(0),
        Some(Value::String(text)) => text.trim().parse::<u32>().unwrap_or(0),
        _ => 0,
    }
}

fn is_hidden_name(value: &str) -> bool {
    value.len() > 1
        && value.starts_with('.')
        && value != ".."
        && !value
            .chars()
            .any(|ch| matches!(ch, '/' | '\\' | '\0') || ch.is_control())
}

fn is_safe_component(value: &str) -> bool {
    if value.is_empty() || value == "." || value == ".." || value.starts_with('.') {
        return false;
    }
    if value.len() > MAX_NAME_BYTES {
        return false;
    }
    if crate::util::has_windows_drive_prefix(value) {
        return false;
    }
    if value.chars().any(|ch| {
        matches!(
            ch,
            '/' | '\\' | '\0' | '<' | '>' | ':' | '"' | '|' | '?' | '*'
        ) || ch.is_control()
    }) {
        return false;
    }
    true
}

fn is_safe_item_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

fn probe_regular_file(item_dir: &Path, filename: &str) -> FileProbe {
    if !is_safe_component(filename) {
        return FileProbe::Outside;
    }
    let candidate = item_dir.join(filename);
    let meta = match fs::symlink_metadata(&candidate) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return FileProbe::Missing,
        Err(_) => return FileProbe::Other,
    };
    if meta.file_type().is_symlink() {
        return FileProbe::Symlink;
    }
    if !meta.file_type().is_file() {
        return FileProbe::Missing;
    }
    let canonical = match fs::canonicalize(&candidate) {
        Ok(path) => strip_verbatim_path(&path),
        Err(_) => return FileProbe::Missing,
    };
    if !canonical.starts_with(item_dir) || canonical == item_dir {
        return FileProbe::Outside;
    }
    FileProbe::Available(canonical)
}

fn read_limited(path: &Path, max_bytes: u64, label: &str) -> Result<Vec<u8>> {
    let meta = fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Err(CoreError::Corrupt(format!("{label} 不是普通文件")));
    }
    if meta.len() > max_bytes {
        return Err(CoreError::Corrupt(format!(
            "{label} 过大（超过 {max_bytes} 字节）"
        )));
    }
    let file = fs::File::open(path)?;
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(max_bytes + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max_bytes {
        return Err(CoreError::Corrupt(format!(
            "{label} 过大（超过 {max_bytes} 字节）"
        )));
    }
    Ok(bytes)
}

fn search_blob(asset: &EagleAsset) -> String {
    let mut parts: Vec<&str> = Vec::with_capacity(
        4 + asset.tags.len() + asset.folder_paths.len() + usize::from(asset.url.is_some()),
    );
    parts.push(asset.name.as_str());
    parts.push(asset.original_filename.as_str());
    parts.push(asset.ext.as_str());
    parts.push(asset.annotation.as_str());
    for tag in &asset.tags {
        parts.push(tag.as_str());
    }
    for path in &asset.folder_paths {
        parts.push(path.as_str());
    }
    if let Some(url) = &asset.url {
        parts.push(url.as_str());
    }
    parts.join(" ").to_lowercase()
}

fn find_folder<'a>(nodes: &'a [EagleFolderNode], id: &str) -> Option<&'a EagleFolderNode> {
    for node in nodes {
        if node.id == id {
            return Some(node);
        }
        if let Some(found) = find_folder(&node.children, id) {
            return Some(found);
        }
    }
    None
}

fn collect_folder_ids(node: &EagleFolderNode, out: &mut HashSet<String>) {
    out.insert(node.id.clone());
    for child in &node.children {
        collect_folder_ids(child, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_component_rejects_traversal_and_hidden_names() {
        for good in ["sunset", "pexels-1", "a.b", "中文 名称"] {
            assert!(is_safe_component(good), "{good}");
        }
        for bad in [
            "",
            ".",
            "..",
            "../outside",
            "a/b",
            "a\\b",
            ".hidden",
            "C:evil",
            "a\0b",
            "a:b",
        ] {
            assert!(!is_safe_component(bad), "{bad}");
        }
        assert!(is_safe_item_id("MGMYDH18YSIS1"));
        assert!(!is_safe_item_id("../evil"));
        assert!(!is_safe_item_id(""));
    }

    #[test]
    fn folder_protection_fails_closed_on_non_empty_password() {
        assert!(!folder_password_protected(None));
        assert!(!folder_password_protected(Some(&Value::String(
            String::new()
        ))));
        assert!(folder_password_protected(Some(&Value::String(
            "c2VjcmV0".into()
        ))));
        assert!(folder_password_protected(Some(&Value::Bool(true))));
        assert!(folder_password_protected(Some(&Value::Number(1.into()))));
    }
}
