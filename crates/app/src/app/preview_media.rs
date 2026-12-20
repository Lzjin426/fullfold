//! 预览层视频（Gallery 视频 / 外部仓库文件夹视频 / Apple 照片视频）的状态与播放入口。
//!
//! 视觉舞台在 `ui/video/preview_stage.rs`；原生 WebView 同步在 `app/standalone_video.rs`。

use crate::state::quiet::AppleVideoPhase;
use crate::state::video::StandaloneVideo;
use crate::*;

/// 预览层当前视频的展示状态（供 QuickLook / Detail 的视频舞台渲染）。
#[derive(Clone)]
pub(crate) struct PreviewVideoUi {
    pub key: String,
    pub title: String,
    pub poster: Option<PathBuf>,
    pub width: u32,
    pub height: u32,
    pub duration_ms: u64,
    pub is_apple: bool,
    pub active: bool,
    pub preparing: bool,
    pub offline: bool,
    pub error: Option<String>,
}

#[derive(Clone)]
pub(super) enum PreviewVideoTarget {
    Gallery { item_id: String },
    QuietFolder { rel: String, abs: PathBuf },
    Apple { local_id: String, filename: String },
}

impl PreviewVideoTarget {
    fn key(&self) -> String {
        match self {
            PreviewVideoTarget::Gallery { item_id } => format!("gallery:{item_id}"),
            PreviewVideoTarget::QuietFolder { rel, .. } => format!("quiet:{rel}"),
            PreviewVideoTarget::Apple { local_id, .. } => format!("apple:{local_id}"),
        }
    }
}

fn video_ext_ok(name: &str) -> bool {
    name.rsplit_once('.')
        .map(|(_, ext)| fullfold_core::quiet_gallery::is_video_ext(&ext.to_ascii_lowercase()))
        .unwrap_or(false)
}

fn find_video_file_under(dir: &std::path::Path, depth: u8) -> Option<PathBuf> {
    let entries = std::fs::read_dir(dir).ok()?;
    let mut subdirs = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if file_name.starts_with('.') {
            continue;
        }
        if path.is_dir() {
            subdirs.push(path);
        } else if video_ext_ok(file_name) {
            return Some(path);
        }
    }
    if depth == 0 {
        return None;
    }
    subdirs.sort();
    for sub in subdirs {
        if let Some(found) = find_video_file_under(&sub, depth - 1) {
            return Some(found);
        }
    }
    None
}

impl AppView {
    // ---------- 预览层视频（Gallery / 文件夹 / Apple） ----------

    /// 当前预览项是否是视频（Gallery 视频 / 外部文件夹视频 / Apple 视频）。
    pub(crate) fn preview_media_is_video(&self, index: usize) -> bool {
        self.preview_video_target(index).is_some()
    }

    /// 当前打开预览（未进入关闭动画）若为视频，返回其稳定 key。
    pub(crate) fn current_preview_video_key(&self) -> Option<String> {
        let ov = self.modal.overlay.as_ref()?;
        if ov.closing {
            return None;
        }
        if let Some(key) = self.apple_live_playing_video_key(ov.index) {
            return Some(key);
        }
        self.preview_video_target(ov.index).map(|target| target.key())
    }

    pub(super) fn preview_video_target(&self, index: usize) -> Option<PreviewVideoTarget> {
        match self.preview_source() {
            PreviewSource::Gallery => {
                let item = self.collection.items.get(index)?;
                (item.kind == ItemKind::Video).then(|| PreviewVideoTarget::Gallery {
                    item_id: item.id.clone(),
                })
            }
            PreviewSource::Quiet => {
                let image = self.quiet.flat.get(index)?;
                if !image.is_video {
                    return None;
                }
                if image.is_apple_photo() {
                    Some(PreviewVideoTarget::Apple {
                        local_id: image.source_id.clone(),
                        filename: image.name.clone(),
                    })
                } else {
                    let root = self.quiet.item_root(index)?;
                    Some(PreviewVideoTarget::QuietFolder {
                        rel: image.rel.clone(),
                        abs: image.abs_path(&root),
                    })
                }
            }
        }
    }

    /// 预览层视频对应的媒体笔记目标（仅主图库图库视频可编辑）。
    pub(crate) fn preview_media_note_target(&self, index: usize) -> Option<crate::state::media_notes::MediaNoteTarget> {
        match self.preview_video_target(index)? {
            PreviewVideoTarget::Gallery { item_id } => Some(
                crate::state::media_notes::MediaNoteTarget::video(item_id, "v0"),
            ),
            PreviewVideoTarget::QuietFolder { .. } | PreviewVideoTarget::Apple { .. } => None,
        }
    }

    /// 预览打开 / 切换时按目标准备好播放器（本地视频直接激活；Apple 云端视频按需下载）。
    pub(crate) fn prepare_preview_media(&mut self, index: usize) {
        // 打开 / 切图先停掉上一张实况在途导出与播放，绝不残留原生播放器。
        self.reset_apple_live_playback();
        self.sync_apple_preview_cancel(index);
        let target = self.preview_video_target(index);
        let apple_video_id = match &target {
            Some(PreviewVideoTarget::Apple { local_id, .. }) => Some(local_id.as_str()),
            _ => None,
        };
        self.focus_apple_video_request(apple_video_id);
        let Some(target) = target else {
            self.stop_standalone_playback();
            return;
        };
        let key = target.key();
        if self
            .video
            .standalone
            .as_ref()
            .is_some_and(|video| video.key == key)
        {
            return;
        }
        self.stop_standalone_playback();
        match target {
            PreviewVideoTarget::Gallery { item_id } => {
                let Some(item) = self
                    .collection
                    .items
                    .iter()
                    .find(|item| item.id == item_id)
                    .cloned()
                else {
                    return;
                };
                let Some(item_dir) = self.library_item_dir(&item) else {
                    return;
                };
                let files_root = item_dir.join("files");
                let Some(file) = find_video_file_under(&files_root, 2) else {
                    return;
                };
                let mount_id = format!(
                    "pv-{}",
                    crate::platform::apple_photos::id_hash_hex(&key)
                );
                self.video.activate_standalone(StandaloneVideo {
                    key,
                    mount_id,
                    video_id: "v0".to_string(),
                    title: item.title.clone(),
                    file,
                    files_root,
                    poster_cover: None,
                    autoplay: true,
                    resume_sec: None,
                    activated_gen: 0,
                    width: item.width,
                    height: item.height,
                });
            }
            PreviewVideoTarget::QuietFolder { rel, abs } => {
                let eagle = self
                    .quiet
                    .item_owner(index)
                    .map(|owner| owner.kind)
                    .or_else(|| self.active_quiet_repo().map(|repo| repo.kind))
                    == Some(fullfold_core::config::settings::ExternalRepoKind::Eagle);
                let abs = if eagle {
                    let Some(root) = self.quiet.item_root(index) else {
                        return;
                    };
                    match crate::state::external_search::validate_quiet_original(
                        fullfold_core::config::settings::ExternalRepoKind::Eagle,
                        &root,
                        &rel,
                        abs,
                    ) {
                        Ok(validated) => validated,
                        Err(_) => return,
                    }
                } else {
                    abs
                };
                if !abs.is_file() {
                    return;
                }
                let Some(files_root) = abs.parent().map(std::path::Path::to_path_buf) else {
                    return;
                };
                let (width, height) = self
                    .quiet
                    .flat
                    .get(index)
                    .map(|image| (image.width, image.height))
                    .unwrap_or((0, 0));
                let title = self
                    .quiet
                    .flat
                    .get(index)
                    .map(|image| image.name.clone())
                    .unwrap_or_default();
                let mount_id = format!(
                    "pv-{}",
                    crate::platform::apple_photos::id_hash_hex(&key)
                );
                self.video.activate_standalone(StandaloneVideo {
                    key,
                    mount_id,
                    video_id: "v0".to_string(),
                    title,
                    file: abs,
                    files_root,
                    poster_cover: None,
                    autoplay: true,
                    resume_sec: None,
                    activated_gen: 0,
                    width,
                    height,
                });
            }
            PreviewVideoTarget::Apple { local_id, filename } => {
                let Some(dest) = self.apple_video_cache_path(&local_id, &filename) else {
                    return;
                };
                match self.quiet.apple.videos.get(&local_id).cloned() {
                    Some(AppleVideoPhase::Ready(path)) if path.is_file() => {
                        self.activate_apple_preview_video(&local_id, &filename, &path);
                    }
                    Some(AppleVideoPhase::Preparing)
                    | Some(AppleVideoPhase::CloudOnly)
                    | Some(AppleVideoPhase::Failed(_)) => {}
                    _ => {
                        if dest.is_file() {
                            self.quiet
                                .apple
                                .videos
                                .insert(local_id.clone(), AppleVideoPhase::Ready(dest.clone()));
                            self.activate_apple_preview_video(&local_id, &filename, &dest);
                        } else {
                            self.start_apple_video_prepare(local_id, filename, dest);
                        }
                    }
                }
            }
        }
    }

    pub(super) fn activate_apple_preview_video(&mut self, local_id: &str, filename: &str, path: &std::path::Path) {
        let key = format!("apple:{local_id}");
        if self
            .video
            .standalone
            .as_ref()
            .is_some_and(|video| video.key == key && video.file == path)
        {
            return;
        }
        let image = self
            .quiet
            .flat
            .iter()
            .find(|image| image.source_id == local_id)
            .cloned();
        let width = image.as_ref().map(|img| img.width).unwrap_or(0);
        let height = image.as_ref().map(|img| img.height).unwrap_or(0);
        let title = image
            .as_ref()
            .map(|img| img.name.clone())
            .unwrap_or_else(|| filename.to_string());
        let Some(files_root) = path.parent().map(std::path::Path::to_path_buf) else {
            return;
        };
        let mount_id = format!(
            "pv-{}",
            crate::platform::apple_photos::id_hash_hex(&key)
        );
        self.video.activate_standalone(StandaloneVideo {
            key,
            mount_id,
            video_id: "v0".to_string(),
            title,
            file: path.to_path_buf(),
            files_root,
            poster_cover: None,
            autoplay: true,
            resume_sec: None,
            activated_gen: 0,
            width,
            height,
        });
    }

    /// 当前预览层视频舞台的展示状态（非视频返回 `None`）。
    pub(crate) fn preview_video_ui(&mut self, index: usize) -> Option<PreviewVideoUi> {
        let target = self.preview_video_target(index)?;
        let key = target.key();
        let active = self
            .video
            .standalone
            .as_ref()
            .is_some_and(|video| video.key == key);
        let (title, width, height, duration_ms, poster, is_apple) = match &target {
            PreviewVideoTarget::Gallery { item_id } => {
                let item = self
                    .collection
                    .items
                    .iter()
                    .find(|item| &item.id == item_id)?
                    .clone();
                let poster = self.thumb_for(item_id, 512);
                (
                    item.title,
                    item.width,
                    item.height,
                    item.duration_ms,
                    poster,
                    false,
                )
            }
            PreviewVideoTarget::QuietFolder { .. } => {
                let image = self.quiet.flat.get(index)?.clone();
                let root = self.quiet.item_root(index)?;
                let eagle = self.quiet_image_is_eagle(index);
                let poster = self.quiet.thumbs.thumb(&image, index, &root, &self.bg, 512, eagle);
                (
                    image.name,
                    image.width,
                    image.height,
                    image.duration_ms,
                    poster,
                    false,
                )
            }
            PreviewVideoTarget::Apple { .. } => {
                let image = self.quiet.flat.get(index)?.clone();
                let root = self.quiet.item_root(index)?;
                let poster = self.quiet.thumbs.thumb(&image, index, &root, &self.bg, 512, false);
                (
                    image.name,
                    image.width,
                    image.height,
                    image.duration_ms,
                    poster,
                    true,
                )
            }
        };
        let mut preparing = false;
        let mut offline = false;
        let mut error = None;
        match &target {
            PreviewVideoTarget::Gallery { item_id } => {
                if !active {
                    if let Some(item) = self.collection.items.iter().find(|i| &i.id == item_id) {
                        let missing = self
                            .library_item_dir(item)
                            .map(|dir| find_video_file_under(&dir.join("files"), 2).is_none())
                            .unwrap_or(true);
                        if missing {
                            error = Some(crate::i18n::t("未找到本地视频文件，可能已被移动或删除").to_string());
                        }
                    }
                }
            }
            PreviewVideoTarget::QuietFolder { abs, .. } => {
                if !active && !abs.is_file() {
                    error = Some(crate::i18n::t("本地视频文件不存在或已被移动").to_string());
                }
            }
            PreviewVideoTarget::Apple { local_id, .. } => {
                match self.quiet.apple.videos.get(local_id) {
                    Some(AppleVideoPhase::Preparing) => preparing = true,
                    Some(AppleVideoPhase::CloudOnly) => offline = true,
                    Some(AppleVideoPhase::Failed(message)) => {
                        error = Some(message.clone());
                    }
                    Some(AppleVideoPhase::Ready(path)) if !path.is_file() => {
                        error = Some(crate::i18n::t("本地视频缓存已失效，请重试").to_string());
                    }
                    _ => {}
                }
            }
        }
        Some(PreviewVideoUi {
            key,
            title,
            poster,
            width,
            height,
            duration_ms,
            is_apple,
            active,
            preparing,
            offline,
            error,
        })
    }

}
