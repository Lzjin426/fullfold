//! iCloud 照片视图的派生计数缓存：头栏视图计数、侧栏「已导入」与相簿计数。
//!
//! 只在清单指针、相簿版本或导入集合版本变化时计算一次；每帧 O(1) 读取，
//! 不再每帧构建可见 HashSet、遍历全库或克隆整份 `album.asset_ids`。

use std::collections::HashSet;
use std::rc::Rc;

use fullfold_core::apple_photos::ApplePhotoAlbum;
use fullfold_core::quiet_gallery::{QuietGallery, QuietImage};

use super::quiet::{ApplePhotosState, QuietState};
use crate::ui::quiet_gallery_view::{QuietGalleryPhase, QuietThumbCache};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AppleAlbumRow {
    pub(crate) id: String,
    pub(crate) title: String,
    pub(crate) count: usize,
}

#[derive(Default)]
pub(crate) struct AppleDerivedCache {
    view_counts: Option<(Rc<QuietGallery>, (usize, usize))>,
    pub(crate) view_builds: u64,
    pub(crate) visible_builds: u64,
    pub(crate) imported_builds: u64,
    pub(crate) album_builds: u64,
    flat_ref: Option<Rc<Vec<QuietImage>>>,
    visible_ids: HashSet<String>,
    imported_key: Option<(usize, usize, u64)>,
    imported_count: Option<usize>,
    album_key: Option<(usize, usize, u64)>,
    album_rows: Rc<Vec<AppleAlbumRow>>,
}

impl AppleDerivedCache {
    pub(crate) fn clear(&mut self) {
        let view_builds = self.view_builds;
        let visible_builds = self.visible_builds;
        let imported_builds = self.imported_builds;
        let album_builds = self.album_builds;
        *self = Self::default();
        self.view_builds = view_builds;
        self.visible_builds = visible_builds;
        self.imported_builds = imported_builds;
        self.album_builds = album_builds;
    }

    fn count_gallery(phase: &QuietGalleryPhase) -> (usize, usize) {
        let QuietGalleryPhase::Ready(gallery) = phase else {
            return (0, 0);
        };
        let mut all = 0usize;
        let mut favorites = 0usize;
        for image in gallery
            .groups
            .iter()
            .flat_map(|group| group.images.iter())
            .chain(gallery.uncategorized.iter())
        {
            all += 1;
            if image.favorite {
                favorites += 1;
            }
        }
        (all, favorites)
    }

    pub(crate) fn view_counts(&mut self, phase: &QuietGalleryPhase) -> (usize, usize) {
        let QuietGalleryPhase::Ready(gallery) = phase else {
            return (0, 0);
        };
        if let Some((held, counts)) = &self.view_counts
            && Rc::ptr_eq(held, gallery)
        {
            return *counts;
        }
        let counts = Self::count_gallery(phase);
        self.view_builds = self.view_builds.wrapping_add(1);
        self.view_counts = Some((Rc::clone(gallery), counts));
        counts
    }

    /// 只读快照（不推进缓存代次）：供 devtools 状态文件在不可变借用下读取计数。
    pub(crate) fn cached_view_counts(&self, phase: &QuietGalleryPhase) -> (usize, usize) {
        if let QuietGalleryPhase::Ready(gallery) = phase
            && let Some((held, counts)) = &self.view_counts
            && Rc::ptr_eq(held, gallery)
        {
            return *counts;
        }
        Self::count_gallery(phase)
    }

    fn ensure_flat(&mut self, flat: &Rc<Vec<QuietImage>>) {
        if self
            .flat_ref
            .as_ref()
            .is_some_and(|held| Rc::ptr_eq(held, flat))
        {
            return;
        }
        self.visible_builds = self.visible_builds.wrapping_add(1);
        self.flat_ref = Some(Rc::clone(flat));
        self.visible_ids.clear();
        self.visible_ids.reserve(flat.len());
        for image in flat.iter() {
            if !image.source_id.is_empty() {
                self.visible_ids.insert(image.source_id.clone());
            }
        }
        self.imported_key = None;
        self.imported_count = None;
        self.album_key = None;
        self.album_rows = Rc::new(Vec::new());
    }

    pub(crate) fn imported_visible_count(
        &mut self,
        flat: &Rc<Vec<QuietImage>>,
        imported_ids: &HashSet<String>,
        imported_loaded: bool,
        imported_revision: u64,
    ) -> Option<usize> {
        if !imported_loaded {
            return None;
        }
        self.ensure_flat(flat);
        let key = (
            Rc::as_ptr(flat) as *const () as usize,
            flat.len(),
            imported_revision,
        );
        if self.imported_key == Some(key) {
            return self.imported_count;
        }
        let count = if imported_ids.is_empty() {
            0
        } else {
            imported_ids
                .iter()
                .filter(|id| self.visible_ids.contains(id.as_str()))
                .count()
        };
        self.imported_builds = self.imported_builds.wrapping_add(1);
        self.imported_key = Some(key);
        self.imported_count = Some(count);
        Some(count)
    }

    pub(crate) fn album_rows(
        &mut self,
        flat: &Rc<Vec<QuietImage>>,
        albums: &[ApplePhotoAlbum],
        albums_loaded: bool,
        albums_revision: u64,
    ) -> Rc<Vec<AppleAlbumRow>> {
        if !albums_loaded {
            return Rc::new(Vec::new());
        }
        self.ensure_flat(flat);
        let key = (
            Rc::as_ptr(flat) as *const () as usize,
            flat.len(),
            albums_revision,
        );
        if self.album_key == Some(key) {
            return Rc::clone(&self.album_rows);
        }
        let rows: Vec<AppleAlbumRow> = albums
            .iter()
            .filter_map(|album| {
                let count = album
                    .asset_ids
                    .iter()
                    .filter(|id| self.visible_ids.contains(id.as_str()))
                    .count();
                (count > 0).then(|| AppleAlbumRow {
                    id: album.id.clone(),
                    title: album.title.clone(),
                    count,
                })
            })
            .collect();
        self.album_builds = self.album_builds.wrapping_add(1);
        self.album_rows = Rc::new(rows);
        self.album_key = Some(key);
        Rc::clone(&self.album_rows)
    }
}

impl QuietState {
    pub(crate) fn apple_imported_visible_count(&mut self) -> Option<usize> {
        let flat = Rc::clone(&self.flat);
        let ApplePhotosState {
            derived,
            imported_ids,
            imported_loaded,
            imported_revision,
            ..
        } = &mut self.apple;
        derived.imported_visible_count(&flat, imported_ids, *imported_loaded, *imported_revision)
    }

    pub(crate) fn apple_album_rows(&mut self) -> Rc<Vec<AppleAlbumRow>> {
        let flat = Rc::clone(&self.flat);
        let ApplePhotosState {
            derived,
            albums,
            albums_loaded,
            albums_revision,
            ..
        } = &mut self.apple;
        derived.album_rows(&flat, albums, *albums_loaded, *albums_revision)
    }
}

#[cfg(test)]
#[path = "../../tests/unit/apple_derived_tests.rs"]
mod tests;
