//! Preview image asset state resolution (bounded animated playback + static fallback).

use crate::*;

impl AppView {
    /// 主池是否已有该路径的位图就绪句柄（只读查询，不触发加载）。
    fn main_cache_ready(&self, path: Option<&std::path::Path>, cx: &App) -> bool {
        path.is_some_and(|path| self.library.image_cache.read(cx).ready_image(path).is_some())
    }

    /// 预览底垫直接复用主池已就绪位图句柄；绝不退回 reader 池按路径冷解码。
    pub(crate) fn preview_main_underlay_image(
        &self,
        path: &std::path::Path,
        cx: &App,
    ) -> Option<Arc<RenderImage>> {
        self.library.image_cache.read(cx).ready_image(path)
    }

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
            return self.library.thumbs.get(&id, 1024);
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
            // 原图可能还在后台解码出第一帧：仅当主池已有就绪 512 位图时直接复用为底垫，
            // 解码完成后原图盖住/原子撤底垫（不在 reader 池按路径冷解码）。
            let thumb = self.thumb_for(&id, 512);
            let underlay = preview_underlay(&path, thumb)
                .filter(|thumb| self.main_cache_ready(Some(thumb.as_path()), cx));
            return PreviewAssetState::Ready { path, underlay };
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
    fn animated_preview_state(&mut self, id: &str, ext: &str, cx: &App) -> PreviewAssetState {
        if self.fake_backend { return PreviewAssetState::Placeholder; }
        if let Some(path) = self.library.orig_cache.get(id).cloned() {
            // 只有经文件头嗅探确认为可增量解码的动图才把原件交给有界播放器；
            // AVIF/Unknown/静态一律走 1024 静态首帧，绝不直连 GPUI `img(原件)`。
            let decodable = matches!(
                crate::animated_images::cached_animated_probe(&path).map(|probe| probe.state),
                Some(crate::media_sniff::AnimationState::Animated(kind)) if kind.is_decodable()
            );
            if decodable {
                let thumb = self
                    .thumb_for(id, 1024)
                    .or_else(|| self.thumb_for(id, 512));
                let underlay = thumb
                    .filter(|thumb| self.main_cache_ready(Some(thumb.as_path()), cx));
                return PreviewAssetState::Ready { path, underlay };
            }
        }
        if let Some(path) = self.thumb_for(id, 1024) {
            return PreviewAssetState::Ready { path, underlay: None };
        }
        if self.library.thumbs.failed(id, 1024) {
            return PreviewAssetState::Missing(crate::i18n::t("动图首帧缩略图生成失败").into());
        }
        PreviewAssetState::Loading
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
            let underlay = self
                .quiet
                .thumbs
                .get(&(abs.clone(), 512))
                .filter(|thumb| self.main_cache_ready(Some(thumb.as_path()), cx));
            return PreviewAssetState::Ready { path: abs, underlay };
        }
        if quiet_decodable {
            let underlay = self
                .quiet
                .thumbs
                .get(&(abs.clone(), 512))
                .filter(|thumb| self.main_cache_ready(Some(thumb.as_path()), cx));
            return PreviewAssetState::Ready { path: abs, underlay };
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
            let underlay = thumb.filter(|preview| preview != &path);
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
