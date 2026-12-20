//! Apple 照片平台纯逻辑：Live Photo 子类型、动图原件分类与导入文件名规划。
//!
//! 这里不触盘、不调用 PhotoKit，可在 Windows/Linux 单测；macOS 侧仅负责把
//! PhotoKit 元数据/资源字节喂进这些判定。

/// PhotoKit `PHAssetMediaSubtype` 位：截图（1 << 2）与 Live Photo（1 << 3）。
pub(crate) const PHOTO_SUBTYPE_SCREENSHOT: usize = 1 << 2;
pub(crate) const PHOTO_SUBTYPE_LIVE: usize = 1 << 3;

/// PhotoKit `PHAssetResourceType` 常量（避免依赖 Objective-C 头文件）。
pub(crate) const PH_RESOURCE_PHOTO: isize = 1;
pub(crate) const PH_RESOURCE_VIDEO: isize = 2;
pub(crate) const PH_RESOURCE_FULL_SIZE_PHOTO: isize = 5;
pub(crate) const PH_RESOURCE_FULL_SIZE_VIDEO: isize = 6;
pub(crate) const PH_RESOURCE_PAIRED_VIDEO: isize = 9;
pub(crate) const PH_RESOURCE_FULL_SIZE_PAIRED_VIDEO: isize = 10;

/// Live Photo 伴生视频资源优先级：完整分辨率优先，其次普通 PairedVideo。
pub(crate) const LIVE_PHOTO_VIDEO_RESOURCE_TYPES: &[isize] = &[
    PH_RESOURCE_FULL_SIZE_PAIRED_VIDEO,
    PH_RESOURCE_PAIRED_VIDEO,
];

/// 支持动画的原件类别（保持原始字节，不误转静态 JPEG）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum AnimatedOriginalKind {
    Gif,
    WebP,
    Apng,
    Avif,
}

impl AnimatedOriginalKind {
    /// 交给 core 导入时应使用的扩展名（APNG 走 PNG 通道，原字节保留全部帧）。
    pub(crate) fn import_ext(self) -> &'static str {
        match self {
            Self::Gif => "gif",
            Self::WebP => "webp",
            Self::Apng => "png",
            Self::Avif => "avif",
        }
    }

    pub(crate) fn is_modern(self) -> bool {
        matches!(self, Self::Avif)
    }
}

/// 导入策略：保留原件字节 vs 现代容器需要独立静态预览。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AnimatedOriginalAction {
    /// GIF / WebP / APNG：core 可直接按 `import_ext` 原样入库，帧数据保留。
    PreserveBytes { kind: AnimatedOriginalKind },
    /// 动效 AVIF：必须保留原件，并由平台/应用生成独立静态预览；core 当前不支持直接导入。
    NeedsModernPreview { kind: AnimatedOriginalKind },
}

impl AnimatedOriginalAction {
    pub(crate) fn kind(self) -> AnimatedOriginalKind {
        match self {
            Self::PreserveBytes { kind } | Self::NeedsModernPreview { kind } => kind,
        }
    }

    pub(crate) fn import_ext(self) -> &'static str {
        self.kind().import_ext()
    }
}

pub(crate) fn is_live_photo_subtypes(media_subtypes: usize) -> bool {
    media_subtypes & PHOTO_SUBTYPE_LIVE != 0
}

pub(crate) fn is_screenshot_subtypes(media_subtypes: usize) -> bool {
    media_subtypes & PHOTO_SUBTYPE_SCREENSHOT != 0
}

/// 从文件头识别真动图原件（静态 WebP/AVIF 返回 `None`）。
pub(crate) fn sniff_animated_original(bytes: &[u8]) -> Option<AnimatedOriginalKind> {
    let kind = crate::media_sniff::sniff_animated_bytes(bytes)?;
    Some(match kind {
        crate::media_sniff::AnimatedKind::Gif => AnimatedOriginalKind::Gif,
        crate::media_sniff::AnimatedKind::WebP => AnimatedOriginalKind::WebP,
        crate::media_sniff::AnimatedKind::Apng => AnimatedOriginalKind::Apng,
        crate::media_sniff::AnimatedKind::Avif => AnimatedOriginalKind::Avif,
    })
}

/// 动图原件导入分类；静态图/无法识别返回 `None`（沿用既有直接导入或转码路径）。
pub(crate) fn classify_animated_original(
    filename: &str,
    bytes: &[u8],
) -> Option<AnimatedOriginalAction> {
    let kind = sniff_animated_original(bytes)?;
    let _ = filename;
    Some(if kind.is_modern() {
        AnimatedOriginalAction::NeedsModernPreview { kind }
    } else {
        AnimatedOriginalAction::PreserveBytes { kind }
    })
}

fn base_filename(filename: &str) -> &str {
    let trimmed = filename.trim();
    trimmed
        .rsplit(['/', '\\'])
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or("照片")
}

fn stem_of(filename: &str) -> &str {
    let base = base_filename(filename);
    match base.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => stem,
        _ => base,
    }
}

/// 保留原件的导入文件名：替换成 core 可接收的扩展名（APNG → png 等）。
pub(crate) fn preserved_import_filename(filename: &str, action: AnimatedOriginalAction) -> String {
    format!("{}.{}", stem_of(filename), action.import_ext())
}

/// Live Photo 导入规划：照片原件保留文件名，伴生视频存为同名 `.mov`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LivePhotoImportPlan {
    pub photo_filename: String,
    pub companion_video_filename: String,
}

pub(crate) fn live_photo_import_plan(photo_filename: &str) -> LivePhotoImportPlan {
    let base = base_filename(photo_filename);
    let photo_filename = if base.rsplit_once('.').is_some() {
        base.to_string()
    } else {
        format!("{base}.jpg")
    };
    let companion_video_filename = format!("{}.mov", stem_of(base));
    LivePhotoImportPlan {
        photo_filename,
        companion_video_filename,
    }
}
