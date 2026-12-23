//! Preview image asset state resolution (bounded animated playback + static fallback).

use crate::*;

impl AppView {
    /// 灯箱当前展示的图片资源路径（原图就绪取原图，未就绪取静态缩略图；动图是否原件由有界播放器按嗅探结果决定）。
    pub(crate) fn preview_image_path(&mut self, idx: usize) -> Option<PathBuf> {
        if self.modal.overlay.as_ref().is_some_and(|ov| ov.source == PreviewSource::Quiet) {
            return None;
        }
        let (id, ext) = {
            let item = self.collection.items.get(idx)?;
            (item.id.clone(), item.ext.clone())
        };
        if let Some(path) = self.library.orig_cache.get(&id).cloned() {
            return Some(path);
        }
        if crate::media_sniff::ext_is_always_animated(&ext) {
            return self
                .library
                .thumbs
                .get(&id, 1024)
                .or_else(|| self.library.thumbs.get(&id, 512));
        }
        if crate::media_sniff::ext_needs_sniff(&ext) {
            // 原图未到：WebP/AVIF 先展示缩略图，原图到达后再按文件头定夺。
            return self
                .library
                .thumbs
                .get(&id, 1024)
                .or_else(|| self.library.thumbs.get(&id, 512));
        }
        self.library.orig_cache.get(&id).cloned().or_else(|| {
            self.library.thumbs.get(&id, 512)
        })
    }

    /// 当前预览条目的真实源文件路径（供 Loading / Placeholder 阶段嗅探透明线索，
    /// 只做路径拼装/存在性检查，不发起后台任务）。
    pub(crate) fn preview_source_path(&self) -> Option<PathBuf> {
        let ix = self.modal.overlay.as_ref()?.index;
        match self.preview_source() {
            PreviewSource::Gallery => {
                let item = self.collection.items.get(ix)?;
                self.gallery_preview_source_path(item)
            }
            PreviewSource::Quiet => {
                let image = self.quiet.flat.get(ix)?;
                // Apple 照片源在系统相册内，无本地文件可嗅探（不凭扩展名猜透明）。
                if image.is_apple_photo() {
                    return None;
                }
                let root = self.quiet.item_root(ix)?;
                Some(image.abs_path(&root))
            }
        }
    }

    /// 图库条目的本地显示源路径：与 core `display_source` 同序尝试派生 render、
    /// 原图与封面/首帧；虚拟/示范库不可读时返回 `None`。
    #[cfg(not(target_family = "wasm"))]
    fn gallery_preview_source_path(&self, item: &ItemSummary) -> Option<PathBuf> {
        if self.fake_backend {
            return None;
        }
        let dir = self.library_item_dir(item)?;
        let files = dir.join("files");
        if item.kind == ItemKind::Image {
            let render = files.join("render.png");
            if render.is_file() {
                return Some(render);
            }
            let ext = item.ext.trim().trim_start_matches('.').to_ascii_lowercase();
            if !ext.is_empty() {
                let original = files.join(format!("original.{ext}"));
                if original.is_file() {
                    return Some(original);
                }
            }
            let mut first: Option<PathBuf> = None;
            for entry in std::fs::read_dir(&files).ok()?.flatten() {
                let path = entry.path();
                if !path.is_file() {
                    continue;
                }
                let stem = path.file_stem().and_then(|s| s.to_str());
                if stem == Some("original") {
                    return Some(path);
                }
                if stem != Some("poster") && first.is_none() {
                    first = Some(path);
                }
            }
            return first;
        }
        for rel in [
            "files/cover.png",
            "files/cover.jpg",
            "files/cover.jpeg",
            "files/cover.webp",
            "files/poster.jpg",
            "files/poster.png",
            "files/poster.webp",
        ] {
            let path = dir.join(rel);
            if path.is_file() {
                return Some(path);
            }
        }
        None
    }

    #[cfg(target_family = "wasm")]
    fn gallery_preview_source_path(&self, _item: &ItemSummary) -> Option<PathBuf> {
        None
    }

    /// 预览资产是否应垫方案 A 棋盘格：Ready / Underlay 按显示资源真实文件头，
    /// Loading / Placeholder 按可读源文件真实文件头（虚拟/不可读路径不猜透明）。
    pub(crate) fn preview_asset_transparent(&self, asset: &PreviewAssetState) -> bool {
        crate::transparency::preview_asset_has_transparency_with_source(
            asset,
            self.preview_source_path().as_deref(),
        )
    }

    /// 静态图走原图；动图原件就绪后交有界播放器，未到前先展示静态缩略图。
    pub(crate) fn preview_asset_state(&mut self, idx: usize, cx: &App) -> PreviewAssetState {
        if self.modal.overlay.as_ref().is_some_and(|ov| ov.source == PreviewSource::Quiet) {
            return self.quiet_preview_asset_state(idx, cx);
        }
        let Some((id, ext)) = self.collection.items.get(idx).map(|item| (item.id.clone(), item.ext.clone()))
        else {
            return PreviewAssetState::Placeholder;
        };
        if crate::media_sniff::ext_is_always_animated(&ext) {
            return self.animated_preview_state(&id, ext.as_str(), cx);
        }
        if let Some(err) = self.library.orig_failed.get(&id).cloned() {
            // 原图加载失败时直接报「原图丢失」；仅 WebP/AVIF 且已有静态缩略图时允许回退缩略图，避免卡在永久 Loading。
            let fallback_ext = ext.eq_ignore_ascii_case("webp") || ext.eq_ignore_ascii_case("avif");
            if !fallback_ext || self.thumb_for(&id, 512).is_none() {
                return PreviewAssetState::Missing(err);
            }
        }
        if let Some(path) = self.library.orig_cache.get(&id).cloned() {
            let animated = matches!(
                crate::animated_images::cached_animated_probe(&path).map(|probe| probe.state),
                Some(crate::media_sniff::AnimationState::Animated(_))
                    | Some(crate::media_sniff::AnimationState::Unknown)
            );
            if animated {
                return self.animated_preview_state(&id, &ext, cx);
            }
            // 原图可能还在后台解码出第一帧：仅不透明格式且主池已有就绪 512 位图时携带底垫，
            // 解码完成后原图盖住/原子撤底垫（不在 reader 池按路径冷解码）。
            let thumb = self.thumb_for(&id, 512);
            let cache = self.library.image_cache.read(cx);
            return ready_preview_state(path, thumb, false, &cache);
        }
        if self.fake_backend {
            return PreviewAssetState::Placeholder;
        }
        // 原图未就绪时先展示图库已有的 512 缩略图，同时只发一次原图请求。
        let thumb = self.thumb_for(&id, 512);
        if !self.library.orig_pending.contains(&id) && !self.library.orig_failed.contains_key(&id) {
            let _ = self.original_for_preview(&id);
        }
        match thumb {
            Some(path) => PreviewAssetState::Ready {
                path,
                underlay: None,
            },
            None => PreviewAssetState::Loading,
        }
    }

    /// 钉住当前预览正在显示的主图：主图库原图、Quiet 本地原图、Apple 高清预览
    /// `previews/<hash>.jpg` 一律钉在阅读器/预览缓存里，不因来源不同而漏钉。
    /// 仅排除真正交由 `animated_images` 有界播放器管理的可解码动图原件；
    /// 当前没有可显示的主图（加载态底垫/占位）时立即解除旧钉住，绝不留旧 pin。
    pub(crate) fn hold_preview_asset(&self, asset: &PreviewAssetState, cx: &mut Context<Self>) {
        let path = match asset {
            PreviewAssetState::Ready { path, .. } => Some(path),
            _ => None,
        };
        let cache = self.library.reader_image_cache.clone();
        let pin = path.filter(|path| {
            // 真正可解码动图走 `animated_images` 帧预算与纹理管理，不进静态图缓存；
            // 静态 WebP / AVIF 首帧等仍按普通图片钉住当前显示路径。
            !matches!(
                crate::animated_images::cached_animated_probe(path).map(|probe| probe.state),
                Some(crate::media_sniff::AnimationState::Animated(kind)) if kind.is_decodable()
            )
        });
        match pin {
            Some(path) => {
                let resource = Resource::Path(path.clone().into());
                cache.update(cx, |cache, _| cache.pin_visible(&resource));
            }
            None => {
                cache.update(cx, |cache, _| cache.unpin_visible());
            }
        }
    }

    /// 显式解除当前预览主图钉住（关闭 / 立即关闭 / 切图 / 切空间出口统一调用）。
    pub(crate) fn unpin_preview_visible(&self, cx: &mut Context<Self>) {
        let cache = self.library.reader_image_cache.clone();
        cache.update(cx, |cache, _| cache.unpin_visible());
    }

    /// 真动图：原件就绪则交有界动图播放器；原件未到前先展示 1024 静态首帧。
    fn animated_preview_state(&mut self, id: &str, _ext: &str, cx: &App) -> PreviewAssetState {
        if self.fake_backend { return PreviewAssetState::Placeholder; }
        if let Some(path) = self.library.orig_cache.get(id).cloned() {
            // 只有经文件头嗅探确认为可增量解码的动图才把原件交给有界播放器；
            // AVIF/Unknown/静态一律走 1024 静态首帧，绝不直连 GPUI `img(原件)`。
            let decodable = matches!(
                crate::animated_images::cached_animated_probe(&path).map(|probe| probe.state),
                Some(crate::media_sniff::AnimationState::Animated(kind)) if kind.is_decodable()
            );
            if decodable {
                // 可解码动图由有界播放器直接作为主图，不挂常驻 512 底垫（透明动画不透底）。
                let cache = self.library.image_cache.read(cx);
                return ready_preview_state(path, None, true, &cache);
            }
        }
        let thumb_1024 = self.thumb_for(id, 1024);
        let thumb_512 = if thumb_1024.is_some() {
            None
        } else {
            self.thumb_for(id, 512)
        };
        animated_thumb_choice(thumb_1024, thumb_512, self.library.thumbs.failed(id, 1024))
    }

    /// Quiet 图片预览资源：静态格式直接用原图，动图与 GPUI 不一定能解码的格式用静态缩略图。
    pub(crate) fn quiet_preview_asset_state(&mut self, idx: usize, cx: &App) -> PreviewAssetState {
        let Some(image) = self.quiet.flat.get(idx).cloned() else {
            return PreviewAssetState::Placeholder;
        };
        if image.is_apple_photo() {
            return self.quiet_apple_preview_state(idx);
        }
        let Some(root) = self.quiet.item_root(idx) else {
            return PreviewAssetState::Missing(crate::i18n::t("外部仓库目录当前不可用").into());
        };
        let is_eagle = self
            .quiet
            .item_owner(idx)
            .map(|owner| owner.kind)
            .or_else(|| self.active_quiet_repo().map(|repo| repo.kind))
            == Some(fullfold_core::config::settings::ExternalRepoKind::Eagle);
        let abs = if is_eagle {
            let cached = self
                .modal
                .overlay
                .as_ref()
                .and_then(|overlay| overlay.preview_quiet_guard.as_ref())
                .filter(|guard| guard.index == idx && guard.root == root && guard.rel == image.rel)
                .map(|guard| guard.result.clone());
            let result = match cached {
                Some(result) => result,
                None => {
                    let result = crate::state::external_search::validate_quiet_original(
                        fullfold_core::config::settings::ExternalRepoKind::Eagle,
                        &root,
                        &image.rel,
                        image.abs_path(&root),
                    );
                    if let Some(overlay) = &mut self.modal.overlay {
                        overlay.preview_quiet_guard = Some(PreviewQuietGuard {
                            index: idx,
                            root: root.clone(),
                            rel: image.rel.clone(),
                            result: result.clone(),
                        });
                    }
                    result
                }
            };
            match result {
                Ok(path) => path,
                Err(message) => {
                    return PreviewAssetState::Missing(crate::i18n::tf(
                        "Eagle 原图不可用：{message}",
                        &[("message", message)],
                    ));
                }
            }
        } else {
            image.abs_path(&root)
        };
        if !abs.is_file() {
            return PreviewAssetState::Missing(crate::i18n::tf("图片文件不存在：{}", &[("0", format!("{}", abs.display()))]));
        }
        let quiet_state = crate::animated_images::cached_animated_probe(&abs).map(|probe| probe.state);
        let quiet_decodable = matches!(
            quiet_state,
            Some(crate::media_sniff::AnimationState::Animated(kind)) if kind.is_decodable()
        );
        if !quiet_needs_static_thumb(&image.ext()) && !quiet_decodable {
            let thumb = self.quiet.thumbs.get(&(abs.clone(), 512));
            let cache = self.library.image_cache.read(cx);
            return ready_preview_state(abs, thumb, false, &cache);
        }
        if quiet_decodable {
            // 透明/可解码动图走播放器等主图路径，不保留静止 512 底垫。
            return PreviewAssetState::Ready {
                path: abs,
                underlay: None,
            };
        }
        let key1024 = (abs.clone(), 1024);
        if let Some(big) = self.quiet.thumbs.get(&key1024) {
            return PreviewAssetState::Ready {
                path: big,
                underlay: None,
            };
        }
        if let Some(small) = self.quiet.thumbs.get(&(abs.clone(), 512)) {
            // 1024 还在后台生成：先把 512 顶上来，随之请求高清图。
            self.quiet.thumbs.request_pinned(&key1024, &self.bg);
            return PreviewAssetState::Ready {
                path: small,
                underlay: None,
            };
        }
        if self.quiet.thumbs.failed(&(abs.clone(), 512))
            && self.quiet.thumbs.failed(&key1024)
        {
            return PreviewAssetState::Missing(crate::i18n::t("这张 Quiet 图片暂时无法解码").into());
        }
        self.quiet.thumbs.request_pinned(&key1024, &self.bg);
        PreviewAssetState::Loading
    }

}

/// 动图首帧缩略图选择（纯函数）：1024 就绪优先，其次用已就绪 512 兜底，避免长时间 Loading。
pub(crate) fn animated_thumb_choice(
    thumb_1024: Option<PathBuf>,
    thumb_512: Option<PathBuf>,
    failed_1024: bool,
) -> PreviewAssetState {
    if let Some(path) = thumb_1024 {
        return PreviewAssetState::Ready { path, underlay: None };
    }
    if let Some(path) = thumb_512 {
        return PreviewAssetState::Ready { path, underlay: None };
    }
    if failed_1024 {
        return PreviewAssetState::Missing(crate::i18n::t("动图首帧缩略图生成失败").into());
    }
    PreviewAssetState::Loading
}

/// Apple 照片预览状态映射（纯函数，便于单测）：只有高清预览 Ready 才走 `Ready` 主图；
/// 加载/离线/失败/取消阶段若已有 512 缩略图，只作为明确 `Underlay` 底垫呈现，
/// 绝不把低清缩略图冒充高清主图 `Ready.path`。
pub(crate) fn apple_preview_asset_state(
    phase: Option<crate::state::quiet::ApplePreviewPhase>,
    thumb: Option<PathBuf>,
) -> PreviewAssetState {
    use crate::state::quiet::ApplePreviewPhase;
    match phase {
        Some(ApplePreviewPhase::Ready(path)) => {
            let underlay = underlay_visible(&path, thumb.filter(|preview| preview != &path));
            PreviewAssetState::Ready { path, underlay }
        }
        Some(ApplePreviewPhase::Loading) | None => match thumb {
            Some(path) => PreviewAssetState::Underlay(path),
            None => PreviewAssetState::Loading,
        },
        Some(ApplePreviewPhase::CloudOnly) => match thumb {
            Some(path) => PreviewAssetState::Underlay(path),
            None => PreviewAssetState::Missing(
                crate::i18n::t(crate::app::CLOUD_OFFLINE_MESSAGE).to_string(),
            ),
        },
        Some(ApplePreviewPhase::Failed(message)) => match thumb {
            Some(path) => PreviewAssetState::Underlay(path),
            None => PreviewAssetState::Missing(message),
        },
        Some(ApplePreviewPhase::Canceled) => match thumb {
            Some(path) => PreviewAssetState::Underlay(path),
            None => PreviewAssetState::Missing(crate::i18n::t("加载已取消").to_string()),
        },
        Some(ApplePreviewPhase::Idle) => match thumb {
            Some(path) => PreviewAssetState::Underlay(path),
            None => PreviewAssetState::Loading,
        },
    }
}

#[cfg(test)]
#[path = "../../tests/unit/apple_preview_asset_tests.rs"]
mod tests;

#[cfg(test)]
mod fallback_tests {
    #[::core::prelude::v1::test]
    fn animated_preview_prefers_ready_512_thumb_without_waiting_for_1024() {
        let src = include_str!("preview_assets.rs");
        let prod = src.split("\n#[cfg(test)]").next().unwrap();
        let path_fn = prod
            .split_once("fn preview_image_path")
            .expect("preview_image_path")
            .1
            .split_once("fn preview_asset_state")
            .expect("preview_asset_state")
            .0;
        let animated_branch = path_fn
            .split_once("ext_is_always_animated")
            .expect("always animated branch")
            .1
            .split_once("if crate::media_sniff::ext_needs_sniff")
            .expect("needs sniff branch")
            .0;
        assert!(
            animated_branch.contains("get(&id, 1024)")
                && animated_branch.contains("get(&id, 512)"),
            "GIF/APNG 路径必须在 1024 未就绪时回退已就绪 512 缩略图"
        );
        let anim_fn = prod
            .split_once("fn animated_preview_state")
            .expect("animated_preview_state")
            .1;
        let anim_fn = anim_fn
            .split_once("fn quiet_preview_asset_state")
            .map(|(head, _)| head)
            .unwrap_or(anim_fn);
        assert!(
            anim_fn.contains("thumb_for(id, 1024)")
                && anim_fn.contains("thumb_for(id, 512)"),
            "动图预览 1024 未生成时必须先用就绪 512 缩略图 Ready 兜底"
        );
    }

    #[::core::prelude::v1::test]
    fn animated_thumb_choice_returns_ready_for_512_without_1024() {
        use std::path::PathBuf;
        use image::ImageEncoder;
        use super::animated_thumb_choice;
        use crate::PreviewAssetState;
        let dir = std::env::temp_dir().join(format!(
            "fullfold-anim-fallback-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p512 = dir.join("anim-512.png");
        let p1024 = dir.join("anim-1024.png");
        // 透明动图首帧缩略图为带 alpha 的 PNG（core `thumb::ensure` 对透明图输出 PNG）。
        let img = image::RgbaImage::from_pixel(4, 4, image::Rgba([0, 0, 0, 0]));
        let mut bytes = Vec::new();
        image::codecs::png::PngEncoder::new(&mut bytes)
            .write_image(img.as_raw(), 4, 4, image::ExtendedColorType::Rgba8)
            .unwrap();
        std::fs::write(&p512, bytes).unwrap();
        let ready_512 = animated_thumb_choice(None, Some(p512.clone()), false);
        match &ready_512 {
            PreviewAssetState::Ready { path, underlay } => {
                assert_eq!(path, &p512);
                assert!(underlay.is_none(), "动图静态首帧不挂常驻底垫");
            }
            other => panic!("仅有 512 时必须首屏 Ready，实际 {other:?}"),
        }
        assert!(
            crate::transparency::preview_asset_has_transparency_with_source(&ready_512, None),
            "透明 GIF 仅有 512 首帧缩略图时首屏必须铺棋盘格"
        );
        match animated_thumb_choice(Some(p1024.clone()), Some(p512.clone()), false) {
            PreviewAssetState::Ready { path, .. } => assert_eq!(path, p1024),
            other => panic!("1024 就绪时应优先 1024，实际 {other:?}"),
        }
        match animated_thumb_choice(None, Some(p512.clone()), true) {
            PreviewAssetState::Ready { path, .. } => assert_eq!(path, p512),
            other => panic!("1024 失败但 512 已就绪时仍应显示 512，实际 {other:?}"),
        }
        assert!(matches!(
            animated_thumb_choice(None, None, true),
            PreviewAssetState::Missing(_)
        ));
        assert!(matches!(
            animated_thumb_choice(None, None, false),
            PreviewAssetState::Loading
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
