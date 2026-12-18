//! iCloud 照片相簿（按需后台读取，含 Limited 范围校验）与「已导入」（按需批量来源匹配）的请求与状态落地。

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use fullfold_core::apple_photos::ApplePhotoAlbumsSnapshot;

use crate::*;

impl AppView {
    /// 按需在后台读取当前授权范围内的用户相簿与「最近添加」；已在当前会话加载或加载中时不重复触发。
    pub(crate) fn request_apple_albums(&mut self, force: bool) {
        if !self.quiet.apple.permission.can_read() || self.apple_content_unverified() {
            return;
        }
        if !force && (self.quiet.apple.albums_loaded || self.quiet.apple.albums_loading) {
            return;
        }
        let Some(repo_id) = self.active_quiet_repo().map(|r| r.id.clone()) else {
            return;
        };
        let limited_ids = if self.quiet.apple.permission.is_limited() {
            match self.quiet.apple_known_limited_ids(&repo_id) {
                Some(ids) => Some(ids),
                None => {
                    self.quiet.apple.albums_error =
                        Some(crate::i18n::t("照片访问范围可能已变化，请重试").to_string());
                    return;
                }
            }
        } else {
            None
        };
        if let Some(cancel) = self.quiet.apple.albums_cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        self.quiet.apple.albums_generation = self.quiet.apple.albums_generation.wrapping_add(1);
        let generation = self.quiet.apple.albums_generation;
        let epoch = self.quiet.apple.checked_epoch;
        let cancel = Arc::new(AtomicBool::new(false));
        self.quiet.apple.albums_cancel = Some(cancel.clone());
        self.quiet.apple.albums_loading = true;
        self.quiet.apple.albums_error = None;
        self.bg.send(Job::ApplePhotosAlbums {
            repo_id,
            generation,
            epoch,
            limited_ids,
            cancel,
        });
    }

    /// 若用户当前打开着相簿面板或「最近添加」，且切回/复焦后尚未加载且无错误，按需补发一次读取。
    pub(crate) fn ensure_apple_albums_fresh(&mut self) {
        if (self.quiet.apple.album_picker_open || self.quiet.apple.recently_added_only)
            && !self.quiet.apple.albums_loaded
            && !self.quiet.apple.albums_loading
            && self.quiet.apple.albums_error.is_none()
        {
            self.request_apple_albums(false);
        }
    }

    pub(crate) fn apply_apple_albums_result(
        &mut self,
        repo_id: String,
        generation: u64,
        epoch: u64,
        result: std::result::Result<ApplePhotoAlbumsSnapshot, String>,
        cx: &mut Context<Self>,
    ) {
        let same_repo = self
            .active_quiet_repo()
            .is_some_and(|r| r.id == repo_id && self.quiet.apple.active);
        let fg_epoch = crate::platform::apple_photos::active_foreground_epoch();
        if self
            .quiet
            .apple
            .settle_albums_reply(generation, epoch, same_repo, fg_epoch, result)
        {
            cx.notify();
        }
    }

    /// 批量查询当前打开资料库中未删除的 Apple 照片来源 ID；切库/导入/删除/恢复后按需调用。
    pub(crate) fn request_apple_imported_ids(&mut self) {
        let Some(root) = self.lib.as_ref().map(|info| info.root.clone()) else {
            self.quiet.apple.clear_imported();
            return;
        };
        if !self.quiet.apple.permission.can_read() {
            return;
        }
        self.quiet.apple.imported_generation = self.quiet.apple.imported_generation.wrapping_add(1);
        let generation = self.quiet.apple.imported_generation;
        self.quiet.apple.imported_loading = true;
        self.quiet.apple.imported_dirty = false;
        self.quiet.apple.imported_error = None;
        self.bg.send(Job::ApplePhotosImportedIds {
            library_root: root,
            generation,
        });
    }

    /// 仅在当前正处于 Apple 照片页时立即刷新；离开照片页仅标脏，不跟随每次 `refresh_stats` 查库。
    pub(crate) fn maybe_refresh_apple_imported(&mut self) {
        if !self.quiet.apple.permission.can_read() {
            return;
        }
        if self.is_apple_repo_active() {
            self.request_apple_imported_ids();
        } else if self.quiet.apple.imported_loaded || self.quiet.apple.imported_only {
            self.quiet.apple.imported_dirty = true;
        }
    }

    /// 进入或恢复 Apple 照片页时若标脏或尚未加载，则按需触发一次批量查询。
    pub(crate) fn ensure_apple_imported_fresh(&mut self) {
        if !self.quiet.apple.permission.can_read() || self.apple_content_unverified() {
            return;
        }
        if self.quiet.apple.imported_dirty
            || (!self.quiet.apple.imported_loaded
                && !self.quiet.apple.imported_loading
                && self.quiet.apple.imported_error.is_none())
        {
            self.request_apple_imported_ids();
        }
    }

    pub(crate) fn apply_apple_imported_ids(
        &mut self,
        library_root: PathBuf,
        generation: u64,
        result: std::result::Result<HashSet<String>, String>,
        cx: &mut Context<Self>,
    ) {
        let same_lib = self.lib.as_ref().is_some_and(|info| info.root == library_root);
        if !same_lib
            || generation != self.quiet.apple.imported_generation
            || !self.quiet.apple.permission.can_read()
        {
            return;
        }
        self.quiet.apple.imported_loading = false;
        self.quiet.apple.imported_revision = self.quiet.apple.imported_revision.wrapping_add(1);
        match result {
            Ok(ids) => {
                self.quiet.apple.imported_ids = ids;
                self.quiet.apple.imported_loaded = true;
                self.quiet.apple.imported_dirty = false;
                self.quiet.apple.imported_error = None;
            }
            Err(err) => {
                self.quiet.apple.imported_ids.clear();
                self.quiet.apple.imported_loaded = false;
                self.quiet.apple.imported_error = Some(err);
            }
        }
        cx.notify();
    }
}
