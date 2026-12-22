//! iCloud 照片时间线：四模式（按年 / 按月 / 按日 / 连续）× 三排列（等高 / 瀑布流 / 方格）。
//!
//! 分组与行模型都在 `apple_timeline_store` 中按键缓存；本文件只负责把虚拟列表
//! 绑定到真实滚动句柄，并用锚点卡片在布局重建后保留滚动位置。

use std::rc::Rc;

use crate::state::quiet::ApplePhotosState;
use fullfold_core::apple_photos::ApplePhotosView;
use gpui_kit::component::v_virtual_list;

use super::*;
use crate::GRID_PAD_X;

#[path = "apple_timeline_layout.rs"]
mod layout;
#[path = "apple_timeline_model.rs"]
mod model;
#[path = "apple_timeline_store.rs"]
mod store;

pub(crate) use layout::{
    APPLE_CARD_THUMB_PX, APPLE_DAY_HEADER_H, APPLE_PREFETCH_MAX_CARDS, AppleCardRect,
    AppleCoverRect, AppleLayoutParams, AppleRowKind, AppleScrollAnchor, AppleTimelineLayout,
    AppleTimelineLayoutKey, AppleVirtualRow, AppleVisibleHit, build_apple_timeline_layout,
};
pub(crate) use model::*;
pub(crate) use store::{AppleRailMonth, AppleTimelineFilterKey, AppleTimelineStore};

#[path = "apple_date_range.rs"]
mod date_range;
pub(crate) use date_range::{
    format_active_date_range, format_ymd, parse_ymd, validate_date_inputs, validate_date_range,
};

#[path = "apple_date_picker_model.rs"]
mod date_picker_model;
pub(crate) use date_picker_model::*;

#[path = "apple_date_picker.rs"]
mod date_picker;

#[path = "apple_filters.rs"]
mod filters;
pub(crate) use filters::apple_album_visible_count;

/// 日标题与三种照片排列共用这一宽度。首次布局还未量到窗口时沿用最小网格宽度。
fn photo_width(content_w: f32, _mode: AppleDateMode, _months: usize) -> f32 {
    (content_w - GRID_PAD_X * 2.0).max(220.0)
}

impl AppView {
    /// 当前筛选条件对应的时间线缓存键（仅小字段，不含清单拷贝）。
    pub(crate) fn apple_timeline_filter_key(
        &self,
        flat: &Rc<Vec<QuietImage>>,
    ) -> AppleTimelineFilterKey {
        AppleTimelineFilterKey {
            flat_ptr: Rc::as_ptr(flat) as *const () as usize,
            flat_len: flat.len(),
            view_favorites: self.quiet.apple.view == ApplePhotosView::Favorites,
            date_mode: self.quiet.apple.date_mode,
            scope_year: self.quiet.apple.scope_year,
            scope_month: self.quiet.apple.scope_month,
            date_from: self.quiet.apple.date_from,
            date_to: self.quiet.apple.date_to,
            media_filter: self.quiet.apple.media_filter,
            hide_screenshots: self.quiet.apple.hide_screenshots,
            recently_added_only: self.quiet.apple.recently_added_only,
            imported_only: self.quiet.apple.imported_only,
            selected_album_id: self.quiet.apple.selected_album_id.clone(),
            albums_revision: self.quiet.apple.albums_revision,
            imported_revision: self.quiet.apple.imported_revision,
        }
    }

    /// 记录下一次渲染要定位到的卡片（日期跳转 / 封面钻取用，布局未变也生效）。
    pub(crate) fn apple_timeline_anchor_to(&mut self, flat_ix: usize, offset_in_viewport: f32) {
        self.quiet
            .apple
            .timeline
            .request_scroll_target(Some(AppleScrollAnchor {
                flat_ix,
                offset_in_viewport,
            }));
    }

    /// 按当前时间线滚动句柄读取真实内容滚动偏移（像素，向下为正）。
    pub(crate) fn apple_timeline_scroll_top(&self) -> f32 {
        let y = -self.quiet.apple.timeline_scroll.offset().y.as_f32();
        if y.is_finite() { y.max(0.0) } else { 0.0 }
    }

    fn apple_timeline_has_extra_filter(&self) -> bool {
        self.quiet.apple.media_filter != AppleMediaFilter::All
            || self.quiet.apple.hide_screenshots
            || self.quiet.apple.recently_added_only
            || self.quiet.apple.imported_only
            || self.quiet.apple.selected_album_id.is_some()
    }

    pub(super) fn render_apple_timeline(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let flat = self.quiet.flat.clone();
        let key = self.apple_timeline_filter_key(&flat);
        let scroll_top = self.apple_timeline_scroll_top();
        let viewport_h = self
            .quiet
            .apple
            .timeline_scroll
            .bounds()
            .size
            .height
            .as_f32();
        let prev_anchor = {
            let timeline = &self.quiet.apple.timeline;
            timeline.last_anchor.or_else(|| {
                timeline
                    .layout()
                    .and_then(|layout| layout.anchor(scroll_top, viewport_h))
            })
        };
        let (layout, layout_rebuilt) = {
            let apple = &mut self.quiet.apple;
            let date_mode = apple.date_mode;
            let layout_mode = apple.layout_mode;
            let ApplePhotosState {
                albums,
                albums_loaded,
                recently_added_ids,
                selected_album_id,
                recently_added_only,
                imported_ids,
                timeline,
                ..
            } = apple;
            // 已选相簿但列表尚未就绪时按空集合处理，绝不误显示全库照片；只借用不克隆。
            let empty_ids: &[String] = &[];
            let album_ids: Option<&[String]> = selected_album_id.as_deref().map(|aid| {
                albums
                    .iter()
                    .find(|a| a.id == aid)
                    .map(|a| a.asset_ids.as_slice())
                    .unwrap_or(empty_ids)
            });
            let recent_ids: Option<&[String]> =
                (*recently_added_only && *albums_loaded).then_some(recently_added_ids.as_slice());
            let before = timeline.layout_builds;
            timeline.ensure_groups(&flat, key, album_ids, recent_ids, imported_ids);
            let params = AppleLayoutParams {
                mode: date_mode,
                layout_mode,
                content_w: self.collection.content_w,
                avail_w: photo_width(
                    self.collection.content_w,
                    date_mode,
                    timeline.rail_months().len(),
                ),
                target_h: (self.navigation.tile_scale * 0.78).clamp(115.0, 240.0),
                tile_scale: self.navigation.tile_scale,
                gap: 7.0,
            };
            let layout = timeline.ensure_layout(flat.as_slice(), &params);
            (layout, timeline.layout_builds != before)
        };
        let handle = self.quiet.apple.timeline_scroll.clone();
        let scroll_target = self.quiet.apple.timeline.scroll_target;
        let resolve_anchor = |a: AppleScrollAnchor| {
            layout.scroll_top_for_anchor(&a).or_else(|| {
                // 年/月封面模式没有逐卡槽位：落到同一日期分组首张封面，避免跳回顶部。
                let groups = self.quiet.apple.timeline.groups();
                let group = groups
                    .iter()
                    .find(|g| g.indices.binary_search(&a.flat_ix).is_ok())?;
                let first = *group.indices.first()?;
                layout.scroll_top_for_anchor(&AppleScrollAnchor {
                    flat_ix: first,
                    offset_in_viewport: 0.0,
                })
            })
        };
        if let Some(y) = self.quiet.pending_scroll_y.take() {
            let y = if y.is_finite() && y > 0.5 { y } else { 0.0 };
            handle.set_offset(point(px(0.), px(-y)));
            self.quiet.apple.timeline.set_anchor(None);
            self.quiet.apple.timeline.request_scroll_target(None);
        } else if let Some(target) = scroll_target {
            if let Some(y) = resolve_anchor(target) {
                handle.set_offset(point(px(0.), px(-y)));
                self.quiet.apple.timeline.set_anchor(Some(target));
            }
            self.quiet.apple.timeline.request_scroll_target(None);
        } else if layout_rebuilt {
            let y = prev_anchor.and_then(resolve_anchor).unwrap_or(0.0);
            handle.set_offset(point(px(0.), px(-y)));
            self.quiet.apple.timeline.set_anchor(None);
        }

        let mut wrap = v_flex().flex_1().min_h(px(0.)).w_full();
        if self.quiet.apple.imported_only {
            wrap = wrap.child(self.render_apple_imported_hint(cx));
            if self.quiet.apple.imported_error.is_some() {
                return wrap.into_any_element();
            }
        }
        let empty_ids = layout.card_count == 0;
        let date_filtered = self.quiet.apple.date_from.is_some()
            || self.quiet.apple.date_to.is_some()
            || self.quiet.apple.scope_year.is_some()
            || self.quiet.apple.scope_month.is_some();
        if empty_ids {
            if date_filtered || self.apple_timeline_has_extra_filter() {
                return wrap
                    .child(self.render_apple_date_empty_state(cx))
                    .into_any_element();
            }
            return wrap.into_any_element();
        }

        // 渲染行前先淘汰本窗口之外的旧队列/等待项，避免快速换屏时旧项占满 96 上限。
        let post_scroll = self.apple_timeline_scroll_top();
        let viewport_now = self
            .quiet
            .apple
            .timeline_scroll
            .bounds()
            .size
            .height
            .as_f32();
        if viewport_now > 0.0 && viewport_now.is_finite() {
            let visible = layout.visible_hits(post_scroll, viewport_now);
            let dir = self.quiet.thumbs.timeline_dir();
            let prefetch =
                layout.prefetch_hits(post_scroll, viewport_now, dir, APPLE_PREFETCH_MAX_CARDS);
            let mut keep = std::collections::HashSet::with_capacity(visible.len() + prefetch.len());
            for hit in visible.iter().chain(prefetch.iter()) {
                keep.insert(hit.flat_ix);
            }
            self.quiet.thumbs.retain_flat_indices(&keep);
        }
        let this = cx.entity();
        let rows = Rc::clone(&layout.sizes);
        let scroll_handle = self.quiet.apple.timeline_scroll.clone();
        let list = v_virtual_list(
            this,
            "apple-timeline-list",
            rows,
            move |app, range, window, cx| app.render_apple_timeline_rows(range, window, cx),
        )
        .track_scroll(&scroll_handle)
        .size_full();
        let list_area = div()
            .relative()
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .child(list)
            .child(Scrollbar::vertical(&scroll_handle).viewport_from_layout());
        wrap.child(list_area).into_any_element()
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/ui_apple_timeline_tests.rs"]
mod tests;
