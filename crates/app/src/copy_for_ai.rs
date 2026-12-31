//! 桌面端「复制给 Agent」适配层：把应用状态里的条目 / 剪藏 / 文件夹 / 标签 / 只读图库
//! 转成引用格式纯函数（`fullfold_core::ai_ref`）所需的输入，并统一默认图库判定。

use std::path::{Path, PathBuf};

use fullfold_core::ai_ref::{
    item_reference, items_reference, read_only_image_reference, tag_reference, AiItemKind,
    AiItemRef, AiLibraryRef, AiReadOnlyImageRef, AiReadOnlySource,
};
use fullfold_core::config::settings::ExternalRepoKind;
use fullfold_core::{Item, ItemKind, ItemSourceKind, ItemSummary};

/// 路径比较：Windows 大小写不敏感，统一分隔符并去掉末尾分隔符。
pub(crate) fn same_path(a: &str, b: &str) -> bool {
    let norm = |value: &str| {
        let mut text = value.trim().replace('\\', "/");
        while text.len() > 1 && text.ends_with('/') {
            text.pop();
        }
        if crate::platform::caps::caps().case_insensitive_fs {
            text.to_ascii_lowercase()
        } else {
            text
        }
    };
    norm(a) == norm(b)
}

/// 判定当前打开的图库是否可按「默认图库」省略 `--library`。
///
/// 只有位于系统默认图库位置、且未被 `FULLFOLD_LIBRARY` 环境变量指到其它位置时才视为默认；
/// 其余情况一律显式追加 `--library "<绝对路径>"` 防止查错库。
pub(crate) fn library_is_default(
    root: &Path,
    default_root: Option<&Path>,
    env_library: Option<&str>,
) -> bool {
    let env_ok = env_library
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .is_none_or(|value| same_path(value, &root.display().to_string()));
    let default_ok = default_root
        .is_some_and(|default| same_path(&default.display().to_string(), &root.display().to_string()));
    env_ok && default_ok
}

/// 当前图库的引用上下文（默认图库判定使用真实默认位置与环境变量）。
pub(crate) fn library_ref(root: &Path) -> AiLibraryRef {
    let default_root = crate::platform::caps::default_library_root();
    let env_library = std::env::var("FULLFOLD_LIBRARY").ok();
    let is_default = library_is_default(root, default_root.as_deref(), env_library.as_deref());
    AiLibraryRef::new(root.to_path_buf(), is_default)
}

/// 显式指定默认图库位置（单测用）。
pub(crate) fn library_ref_with_default(root: &Path, default_root: Option<&Path>) -> AiLibraryRef {
    AiLibraryRef::new(
        root.to_path_buf(),
        library_is_default(root, default_root, None),
    )
}

fn kind_of(kind: ItemKind) -> AiItemKind {
    match kind {
        ItemKind::Image => AiItemKind::Image,
        ItemKind::Article => AiItemKind::Article,
        ItemKind::Video => AiItemKind::Video,
    }
}

/// 列表摘要 → 引用输入。
pub(crate) fn item_ref_from_summary(item: &ItemSummary, trashed: bool) -> AiItemRef {
    AiItemRef {
        id: item.id.clone(),
        title: item.title.clone(),
        kind: kind_of(item.kind),
        tags: item.tags.clone(),
        highlight_count: item.highlight_count,
        source_url: item.source_url.clone(),
        added_at_ms: item.added_at,
        ext: item.ext.clone(),
        trashed,
        quarantine: None,
    }
}

/// 完整条目（阅读器当前文章）→ 引用输入。
pub(crate) fn item_ref_from_detail(
    item: &Item,
    trashed: bool,
    quarantine: Option<fullfold_core::QuarantineReason>,
) -> AiItemRef {
    AiItemRef {
        id: item.id.clone(),
        title: item.title.clone(),
        kind: kind_of(item.kind),
        tags: item.tags.clone(),
        highlight_count: item.highlights.len(),
        source_url: item.source_url.clone(),
        added_at_ms: item.added_at,
        ext: item.ext.clone(),
        trashed,
        quarantine,
    }
}

/// 外部只读图片（外部搜索来源）引用输入；内部条目返回 `None`。
pub(crate) fn read_only_ref_from_summary(item: &ItemSummary) -> Option<AiReadOnlyImageRef> {
    let origin = item.origin.as_ref()?;
    let source = match origin.source {
        ItemSourceKind::Quiet => AiReadOnlySource::Quiet,
        ItemSourceKind::Obsidian => AiReadOnlySource::Obsidian,
        ItemSourceKind::Eagle => AiReadOnlySource::Eagle,
        ItemSourceKind::Folder => AiReadOnlySource::Folder,
        ItemSourceKind::Internal => return None,
    };
    let name = if item.title.trim().is_empty() {
        item.origin
            .as_ref()
            .map(|o| o.rel.rsplit('/').next().unwrap_or(&o.rel).to_string())
            .unwrap_or_default()
    } else {
        item.title.clone()
    };
    Some(AiReadOnlyImageRef {
        source,
        repo_name: Some(origin.repo_name.clone()).filter(|name| !name.trim().is_empty()),
        name,
        path: Some(fullfold_core::ai_ref::external_file_path(&origin.root, &origin.rel)),
        source_id: None,
    })
}

/// Quiet / Obsidian / Folder / Eagle / Apple 照片只读图库图片 → 引用输入。
pub(crate) fn read_only_ref_from_quiet(
    image: &fullfold_core::quiet_gallery::QuietImage,
    repo_kind: Option<ExternalRepoKind>,
    repo_name: Option<&str>,
    root: Option<&Path>,
) -> AiReadOnlyImageRef {
    let repo_name = repo_name.map(str::to_string).filter(|name| !name.trim().is_empty());
    let kind = repo_kind.unwrap_or(ExternalRepoKind::Folder);
    if image.is_apple_photo() || kind == ExternalRepoKind::ApplePhotos {
        return AiReadOnlyImageRef {
            source: AiReadOnlySource::ApplePhotos,
            repo_name,
            name: image.name.clone(),
            path: None,
            source_id: (!image.source_id.is_empty()).then(|| image.source_id.clone()),
        };
    }
    let source = match kind {
        ExternalRepoKind::Quiet => AiReadOnlySource::Quiet,
        ExternalRepoKind::Obsidian => AiReadOnlySource::Obsidian,
        ExternalRepoKind::Eagle => AiReadOnlySource::Eagle,
        ExternalRepoKind::Folder
        | ExternalRepoKind::ApplePhotos
        | ExternalRepoKind::Logseq
        | ExternalRepoKind::SiYuan
        | ExternalRepoKind::Screenshots
        | ExternalRepoKind::Telegram => AiReadOnlySource::Folder,
    };
    let path = root.map(|root| image.abs_path(root));
    AiReadOnlyImageRef {
        source,
        repo_name,
        name: image.name.clone(),
        path,
        source_id: None,
    }
}

/// 外部仓库类型 → 只读引用来源标签。
pub(crate) fn read_only_source(kind: ExternalRepoKind) -> AiReadOnlySource {
    match kind {
        ExternalRepoKind::Quiet => AiReadOnlySource::Quiet,
        ExternalRepoKind::Obsidian => AiReadOnlySource::Obsidian,
        ExternalRepoKind::Eagle => AiReadOnlySource::Eagle,
        ExternalRepoKind::Folder
        | ExternalRepoKind::Logseq
        | ExternalRepoKind::SiYuan
        | ExternalRepoKind::Screenshots
        | ExternalRepoKind::Telegram => AiReadOnlySource::Folder,
        ExternalRepoKind::ApplePhotos => AiReadOnlySource::ApplePhotos,
    }
}

/// 由上下文菜单里的只读路径 / 文件名构造引用输入。
pub(crate) fn read_only_ref_from_path(
    kind: ExternalRepoKind,
    repo_name: Option<&str>,
    name: String,
    path: Option<PathBuf>,
) -> AiReadOnlyImageRef {
    AiReadOnlyImageRef {
        source: read_only_source(kind),
        repo_name: repo_name.map(str::to_string).filter(|name| !name.trim().is_empty()),
        name,
        path,
        source_id: None,
    }
}

/// Apple 照片（系统照片库）只读引用输入：无普通磁盘路径，保留资源标识。
pub(crate) fn apple_readonly_ref(
    repo_name: Option<&str>,
    name: String,
    source_id: String,
) -> AiReadOnlyImageRef {
    AiReadOnlyImageRef {
        source: AiReadOnlySource::ApplePhotos,
        repo_name: repo_name.map(str::to_string).filter(|name| !name.trim().is_empty()),
        name,
        path: None,
        source_id: (!source_id.trim().is_empty()).then_some(source_id),
    }
}

/// 生成单条 / 多条内部条目引用。
pub(crate) fn format_items(library: &AiLibraryRef, items: &[AiItemRef]) -> String {
    items_reference(library, items)
}

/// 生成单条内部条目引用。
pub(crate) fn format_item(library: &AiLibraryRef, item: &AiItemRef) -> String {
    item_reference(library, item)
}

/// 生成标签引用。
pub(crate) fn format_tag(library: &AiLibraryRef, name: &str, count: usize) -> String {
    tag_reference(library, name, count)
}

/// 生成只读图片引用。
pub(crate) fn format_read_only(image: &AiReadOnlyImageRef) -> String {
    read_only_image_reference(image)
}

/// 多选结果通知文案所需的类型统计。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct CopyAiSummary {
    /// 内部图片数量。
    pub(crate) images: usize,
    /// 内部剪藏数量。
    pub(crate) clips: usize,
    /// 只读外部图片数量。
    pub(crate) readonly: usize,
}

impl CopyAiSummary {
    /// 累加单个条目。
    pub(crate) fn add_internal(&mut self, kind: ItemKind) {
        match kind {
            ItemKind::Article => self.clips += 1,
            ItemKind::Image | ItemKind::Video => self.images += 1,
        }
    }

    /// 累加只读图片。
    pub(crate) fn add_readonly(&mut self) {
        self.readonly += 1;
    }
}

#[cfg(test)]
#[path = "../tests/unit/copy_for_ai_tests.rs"]
mod copy_for_ai_tests;
