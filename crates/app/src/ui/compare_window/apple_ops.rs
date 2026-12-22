//! 独立对照窗 Apple / iCloud 照片的 AppView 接入：虚拟地址路由、独立加载状态推进与重试。

#[cfg(not(target_family = "wasm"))]
mod app {
    use super::super::apple::{
        CompareAppleBlock, CompareAppleCancel, CompareApplePhase, CompareAppleResult,
        CompareAppleView, QuietComparePath, compare_apple_asset, compare_apple_gate,
        resolve_apple_compare_index,
    };
    use crate::ui::compare_window::CompareWindowView;
    use crate::ui::compare_window::{CompareSource, compare_apple_key};
    use crate::{AppView, Job, PreviewAssetState};
    use fullfold_core::quiet_gallery::QuietImage;
    use gpui_kit::{Context, WeakEntity};
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    impl AppView {
        fn compare_apple_thumb_for(&mut self, key: &str) -> Option<PathBuf> {
            let local_id = self.compare_windows.apple.entry(key)?.local_id.clone();
            let source = PathBuf::from(format!(
                "{}{}",
                fullfold_core::quiet_gallery::APPLE_PHOTO_SOURCE_PREFIX,
                local_id
            ));
            self.quiet
                .thumbs
                .get(&(source.clone(), 512))
                .or_else(|| self.quiet.thumbs.get(&(source, 256)))
        }

        fn update_compare_apple_view(
            &mut self,
            key: &str,
            asset: PreviewAssetState,
            phase: CompareApplePhase,
            cx: &mut Context<Self>,
        ) {
            let targets: Vec<WeakEntity<CompareWindowView>> = self
                .compare_windows
                .entries
                .iter()
                .filter(|entry| entry.key == key)
                .map(|entry| entry.view.clone())
                .collect();
            for weak in targets {
                if let Some(view) = weak.upgrade() {
                    let asset = asset.clone();
                    let phase = phase.clone();
                    view.update(cx, |view, cx| {
                        view.set_apple_state(asset, phase);
                        cx.notify();
                    });
                }
            }
        }

        /// 打开 Apple 虚拟地址对应的独立对照窗（拖出 / 详情 / 菜单共用）。
        pub(crate) fn open_compare_window_apple(
            &mut self,
            name: Option<String>,
            class: QuietComparePath,
            anchor: Option<(f32, f32)>,
            cx: &mut Context<Self>,
        ) {
            if matches!(class, QuietComparePath::InvalidAppleUri) {
                self.show_notice(crate::i18n::t("无效的 iCloud 照片地址").to_string());
                cx.notify();
                return;
            }
            let Some(index) = resolve_apple_compare_index(&self.quiet.flat, &class) else {
                self.show_notice(
                    crate::i18n::t(
                        "这张照片已不在当前 iCloud 照片列表，可能已被删除或移出授权范围",
                    )
                    .to_string(),
                );
                cx.notify();
                return;
            };
            let Some(image) = self.quiet.flat.get(index).cloned() else {
                return;
            };
            if image.is_video {
                return;
            }
            if !image.is_apple_photo() {
                self.show_notice(crate::i18n::t("无效的 iCloud 照片地址").to_string());
                cx.notify();
                return;
            }
            let Some(root) = self.quiet.item_root(index) else {
                self.show_notice(crate::i18n::t("外部仓库目录当前不可用").to_string());
                cx.notify();
                return;
            };
            let key = compare_apple_key(&image.source_id);
            if self.focus_existing_compare(&key, cx) {
                return;
            }
            let title = name.unwrap_or_else(|| image.name.clone());
            let dims = (image.width > 0 && image.height > 0).then_some((image.width, image.height));
            let (asset, phase, cancel) = self.prepare_compare_apple(&key, &image, &root);
            let source = CompareSource::Apple {
                local_id: image.source_id.clone(),
            };
            let apple = CompareAppleView {
                key: key.clone(),
                phase,
                cancel,
                app: cx.weak_entity(),
            };
            self.spawn_compare_window(
                key,
                title,
                dims,
                source,
                asset,
                None,
                Some(apple),
                anchor,
                cx,
            );
        }

        fn prepare_compare_apple(
            &mut self,
            key: &str,
            image: &QuietImage,
            root: &Path,
        ) -> (PreviewAssetState, CompareApplePhase, Arc<CompareAppleCancel>) {
            let local_id = image.source_id.clone();
            let thumb_source = image.thumb_source(root);
            let key512 = (thumb_source.clone(), 512);
            let key256 = (thumb_source, 256);
            let thumb = self
                .quiet
                .thumbs
                .get(&key512)
                .or_else(|| self.quiet.thumbs.get(&key256));
            if thumb.is_none()
                && !self.quiet.thumbs.failed(&key512)
                && !self.quiet.thumbs.cloud(&key512)
            {
                self.quiet.thumbs.request_pinned(&key512, &self.bg);
            }
            if local_id.is_empty() || local_id.chars().any(|c| c.is_control()) {
                let phase = CompareApplePhase::Blocked(CompareAppleBlock::Removed);
                let cancel = self.compare_windows.apple.put_phase(
                    key,
                    &local_id,
                    image.width,
                    image.height,
                    PathBuf::new(),
                    phase.clone(),
                );
                return (compare_apple_asset(&phase, thumb), phase, cancel);
            }
            let gate = compare_apple_gate(
                self.is_apple_repo_active(),
                self.quiet.apple.permission_checked,
                self.quiet.apple.permission.can_read(),
                self.apple_requests_allowed(),
                true,
            );
            if let Some(block) = gate {
                let phase = CompareApplePhase::Blocked(block);
                let dest = self.apple_preview_cache_path(&local_id).unwrap_or_default();
                let cancel = self.compare_windows.apple.put_phase(
                    key,
                    &local_id,
                    image.width,
                    image.height,
                    dest,
                    phase.clone(),
                );
                return (compare_apple_asset(&phase, thumb), phase, cancel);
            }
            let Some(base) = self.apple_cache_base() else {
                let phase = CompareApplePhase::Blocked(CompareAppleBlock::NoLibrary);
                let cancel = self.compare_windows.apple.put_phase(
                    key,
                    &local_id,
                    image.width,
                    image.height,
                    PathBuf::new(),
                    phase.clone(),
                );
                return (compare_apple_asset(&phase, thumb), phase, cancel);
            };
            let dest = crate::platform::apple_photos::preview_cache_path(&base, &local_id);
            if !crate::platform::apple_photos::is_preview_cache_path(&base, &local_id, &dest)
                || dest.parent().is_none()
            {
                let phase = CompareApplePhase::Failed(
                    crate::i18n::t("无法读取照片图像").to_string(),
                );
                let cancel = self.compare_windows.apple.put_phase(
                    key,
                    &local_id,
                    image.width,
                    image.height,
                    PathBuf::new(),
                    phase.clone(),
                );
                return (compare_apple_asset(&phase, thumb), phase, cancel);
            }
            if crate::platform::apple_photos::reuse_or_discard_preview_cache(
                &dest,
                image.width,
                image.height,
            ) {
                let phase = CompareApplePhase::Ready(dest.clone());
                let cancel = self.compare_windows.apple.put_phase(
                    key,
                    &local_id,
                    image.width,
                    image.height,
                    dest,
                    phase.clone(),
                );
                return (compare_apple_asset(&phase, thumb), phase, cancel);
            }
            let start = self.compare_windows.apple.begin_loading(
                key,
                &local_id,
                image.width,
                image.height,
                dest.clone(),
            );
            self.bg.send(Job::ApplePhotosPreview {
                local_id,
                width: image.width.max(1),
                height: image.height.max(1),
                dest,
                generation: start.generation,
                cancel: start.cancel_flag,
                origin: crate::bg::ApplePreviewOrigin::Compare,
            });
            let phase = CompareApplePhase::Loading;
            (compare_apple_asset(&phase, thumb), phase, start.cancel)
        }

        /// 对照窗 Apple 失败/离线/取消/权限阻塞的显式重试：复用同一取消句柄，推进新代次。
        pub(crate) fn retry_compare_apple(&mut self, key: &str, cx: &mut Context<Self>) {
            self.retry_compare_apple_inner(key, true, cx);
        }

        fn retry_compare_apple_inner(
            &mut self,
            key: &str,
            allow_recheck: bool,
            cx: &mut Context<Self>,
        ) {
            self.compare_windows.prune(cx);
            let Some((local_id, width, height)) = self
                .compare_windows
                .apple
                .entry(key)
                .map(|entry| (entry.local_id.clone(), entry.width, entry.height))
            else {
                return;
            };
            let image_in_list = self.quiet.flat.iter().any(|image| {
                image.is_apple_photo() && image.source_id == local_id && !image.is_video
            });
            let gate = compare_apple_gate(
                self.is_apple_repo_active(),
                self.quiet.apple.permission_checked,
                self.quiet.apple.permission.can_read(),
                self.apple_requests_allowed(),
                image_in_list,
            );
            if matches!(
                gate,
                Some(CompareAppleBlock::Permission | CompareAppleBlock::Verifying)
            ) && allow_recheck
                && self.is_apple_repo_active()
            {
                self.recheck_apple_photos_on_activation(cx);
            }
            let thumb = self.compare_apple_thumb_for(key);
            if let Some(block) = gate {
                let phase = CompareApplePhase::Blocked(block);
                let dest = self.apple_preview_cache_path(&local_id).unwrap_or_default();
                let _ = self.compare_windows.apple.put_phase(
                    key,
                    &local_id,
                    width,
                    height,
                    dest,
                    phase.clone(),
                );
                self.update_compare_apple_view(
                    key,
                    compare_apple_asset(&phase, thumb),
                    phase,
                    cx,
                );
                return;
            }
            if local_id.is_empty() || local_id.chars().any(|c| c.is_control()) {
                let phase = CompareApplePhase::Blocked(CompareAppleBlock::Removed);
                let _ = self.compare_windows.apple.put_phase(
                    key,
                    &local_id,
                    width,
                    height,
                    PathBuf::new(),
                    phase.clone(),
                );
                self.update_compare_apple_view(
                    key,
                    compare_apple_asset(&phase, None),
                    phase,
                    cx,
                );
                return;
            }
            let Some(base) = self.apple_cache_base() else {
                let phase = CompareApplePhase::Blocked(CompareAppleBlock::NoLibrary);
                let _ = self.compare_windows.apple.put_phase(
                    key,
                    &local_id,
                    width,
                    height,
                    PathBuf::new(),
                    phase.clone(),
                );
                self.update_compare_apple_view(
                    key,
                    compare_apple_asset(&phase, thumb),
                    phase,
                    cx,
                );
                return;
            };
            let dest = crate::platform::apple_photos::preview_cache_path(&base, &local_id);
            if !crate::platform::apple_photos::is_preview_cache_path(&base, &local_id, &dest) {
                let phase = CompareApplePhase::Failed(
                    crate::i18n::t("无法读取照片图像").to_string(),
                );
                let _ = self.compare_windows.apple.put_phase(
                    key,
                    &local_id,
                    width,
                    height,
                    PathBuf::new(),
                    phase.clone(),
                );
                self.update_compare_apple_view(
                    key,
                    compare_apple_asset(&phase, thumb),
                    phase,
                    cx,
                );
                return;
            }
            if crate::platform::apple_photos::reuse_or_discard_preview_cache(
                &dest, width, height,
            ) {
                let phase = CompareApplePhase::Ready(dest.clone());
                let _ = self.compare_windows.apple.put_phase(
                    key,
                    &local_id,
                    width,
                    height,
                    dest,
                    phase.clone(),
                );
                self.update_compare_apple_view(
                    key,
                    compare_apple_asset(&phase, thumb),
                    phase,
                    cx,
                );
                return;
            }
            let start = self.compare_windows.apple.begin_loading(
                key,
                &local_id,
                width,
                height,
                dest.clone(),
            );
            self.bg.send(Job::ApplePhotosPreview {
                local_id,
                width: width.max(1),
                height: height.max(1),
                dest,
                generation: start.generation,
                cancel: start.cancel_flag,
                origin: crate::bg::ApplePreviewOrigin::Compare,
            });
            let phase = CompareApplePhase::Loading;
            self.update_compare_apple_view(key, compare_apple_asset(&phase, thumb), phase, cx);
        }

        /// 对照窗 Apple 预览后台回包：仅校验通过且仍有存活对照窗时落地，绝不卡 Loading。
        pub(crate) fn apply_compare_apple_preview_result(
            &mut self,
            local_id: String,
            generation: u64,
            result: crate::bg::AppleFetchOutcome,
            cx: &mut Context<Self>,
        ) {
            self.compare_windows.prune(cx);
            let outcome = match result {
                crate::bg::AppleFetchOutcome::Ready(path) => CompareAppleResult::Ready(path),
                crate::bg::AppleFetchOutcome::ReadyBytes(_) => CompareAppleResult::Failed(
                    crate::i18n::t("无法读取照片图像").to_string(),
                ),
                crate::bg::AppleFetchOutcome::CloudOnly => CompareAppleResult::CloudOnly,
                crate::bg::AppleFetchOutcome::Canceled => CompareAppleResult::Canceled,
                crate::bg::AppleFetchOutcome::TimedOut(message)
                | crate::bg::AppleFetchOutcome::Busy(message)
                | crate::bg::AppleFetchOutcome::Failed(message) => {
                    CompareAppleResult::Failed(message)
                }
            };
            let Some((key, phase)) = self.compare_windows.apple.apply_result(
                &local_id,
                generation,
                outcome,
                |path| path.is_file(),
            ) else {
                return;
            };
            let thumb = self.compare_apple_thumb_for(&key);
            self.update_compare_apple_view(&key, compare_apple_asset(&phase, thumb), phase, cx);
        }

        /// 主窗口缩略图到达后同步对照窗内 Apple 占位/垫底图（不改变加载阶段）。
        pub(crate) fn sync_compare_apple_thumb(&mut self, source: &Path, cx: &mut Context<Self>) {
            let Some(local_id) = crate::platform::apple_photos::source_local_id(source) else {
                return;
            };
            let keys = self.compare_windows.apple.keys_for_local_id(&local_id);
            for key in keys {
                let Some(phase) = self.compare_windows.apple.phase(&key).cloned() else {
                    continue;
                };
                let thumb = self.compare_apple_thumb_for(&key);
                self.update_compare_apple_view(
                    &key,
                    compare_apple_asset(&phase, thumb),
                    phase,
                    cx,
                );
            }
        }

        /// 对照窗异步创建完成时按当前状态回填（窗口创建期间可能已收到回包）。
        pub(crate) fn sync_compare_apple_window(
            &mut self,
            key: &str,
            view: &WeakEntity<CompareWindowView>,
            cx: &mut Context<Self>,
        ) {
            let Some(phase) = self.compare_windows.apple.phase(key).cloned() else {
                return;
            };
            let thumb = self.compare_apple_thumb_for(key);
            let asset = compare_apple_asset(&phase, thumb);
            if let Some(view) = view.upgrade() {
                view.update(cx, |view, cx| {
                    view.set_apple_state(asset, phase);
                    cx.notify();
                });
            }
        }

        /// 权限变化 / 激活复核：Apple 对照窗收回旧缩略图并进入明确阻塞终态（可重试）。
        pub(crate) fn block_apple_compare_windows(
            &mut self,
            block: CompareAppleBlock,
            cx: &mut Context<Self>,
        ) {
            let changed = self.compare_windows.apple.block_all(block);
            for (key, phase) in changed {
                let asset = compare_apple_asset(&phase, None);
                self.update_compare_apple_view(&key, asset, phase, cx);
            }
            cx.notify();
        }

        /// Apple 重扫后目标已不在当前可见清单：明确标为移除，不让旧图/永久 Loading 留在窗内。
        pub(crate) fn sync_compare_apple_after_scan(
            &mut self,
            present_ids: &std::collections::HashSet<String>,
            cx: &mut Context<Self>,
        ) {
            let stale = self.compare_windows.apple.stale_entries(present_ids);
            for (key, local_id, width, height, dest) in stale {
                let phase = CompareApplePhase::Blocked(CompareAppleBlock::Removed);
                let _ = self.compare_windows.apple.put_phase(
                    &key,
                    &local_id,
                    width,
                    height,
                    dest,
                    phase.clone(),
                );
                self.update_compare_apple_view(
                    &key,
                    compare_apple_asset(&phase, None),
                    phase,
                    cx,
                );
            }
            let verifying = self
                .compare_windows
                .apple
                .keys_blocked(CompareAppleBlock::Verifying);
            for key in verifying {
                let present = self
                    .compare_windows
                    .apple
                    .entry(&key)
                    .is_some_and(|entry| present_ids.contains(&entry.local_id));
                if present {
                    self.retry_compare_apple_inner(&key, false, cx);
                }
            }
        }

        /// 核验 / 重扫落地后自动重试仍有效的“检查中”对照窗，不永久停在阻塞态。
        pub(crate) fn retry_verifying_apple_compare(&mut self, cx: &mut Context<Self>) {
            let keys = self
                .compare_windows
                .apple
                .keys_blocked(CompareAppleBlock::Verifying);
            for key in keys {
                self.retry_compare_apple_inner(&key, false, cx);
            }
        }

        /// 权限变化 / 撤权 / 范围变化：关闭所有 Apple 来源对照窗并取消在途请求。
        pub(crate) fn close_apple_compare_windows(&mut self, cx: &mut Context<Self>) {
            self.compare_windows.apple.clear();
            let mut removed = Vec::new();
            self.compare_windows.entries.retain(|entry| {
                if matches!(entry.source, CompareSource::Apple { .. }) {
                    removed.push((entry.key.clone(), entry.handle));
                    false
                } else {
                    true
                }
            });
            for (key, handle) in removed {
                self.compare_windows.tracker.release(&key);
                let _ = handle.update(cx, |_, window, _| window.remove_window());
            }
            cx.notify();
        }
    }
}

#[cfg(target_family = "wasm")]
impl crate::AppView {
    pub(crate) fn close_apple_compare_windows(&mut self, _cx: &mut gpui_kit::Context<Self>) {}
    pub(crate) fn block_apple_compare_windows(
        &mut self,
        _block: crate::ui::compare_window::apple::CompareAppleBlock,
        _cx: &mut gpui_kit::Context<Self>,
    ) {
    }
    pub(crate) fn retry_verifying_apple_compare(&mut self, _cx: &mut gpui_kit::Context<Self>) {}
    pub(crate) fn sync_compare_apple_after_scan(
        &mut self,
        _present_ids: &std::collections::HashSet<String>,
        _cx: &mut gpui_kit::Context<Self>,
    ) {
    }
    pub(crate) fn apply_compare_apple_preview_result(
        &mut self,
        _local_id: String,
        _generation: u64,
        _result: crate::bg::AppleFetchOutcome,
        _cx: &mut gpui_kit::Context<Self>,
    ) {
    }
}
