//! 补丁回包处理：主窗与独立阅读窗共用落库结果，并把权威快照跨窗广播。

use crate::*;
use crate::api::Highlight;

impl AppView {
    pub(crate) fn handle_patched_message(
        &mut self,
        id: ItemId,
        prev_highlights: Vec<Highlight>,
        result: std::result::Result<Item, String>,
        cx: &mut Context<Self>,
    ) {
        if self.reader_popout.is_some() {
            // 独立阅读窗：只更新本窗并广播权威结果，不跑主窗 Quiet 待推/统计副作用。
            self.handle_popout_patched(id, result, cx);
            return;
        }
        match result {
            Ok(mut item) => {
                self.preserve_pending_rating(&mut item);
                // 同步更新单选详情、多选列表与画廊卡片（确保标题立即同步）
                if matches!(&self.collection.sel_item, Some((cur, _, _)) if cur == &id) {
                    let exif = self.collection.sel_item.as_ref().and_then(|(_, _, e)| e.clone());
                    self.collection.sel_item = Some((id.clone(), item.clone(), exif));
                }
                if let Some(slot) = self.collection.sel_items.iter_mut().find(|i| i.id == id) {
                    *slot = item.clone();
                }
                if let Some(slot) = Rc::make_mut(&mut self.collection.items)
                    .iter_mut()
                    .find(|i| i.id == id)
                {
                    slot.title = item.title.clone();
                    slot.favorite = item.favorite;
                    slot.read = item.read;
                    slot.highlight_count = item.highlights.len();
                    slot.tags = item.tags.clone();
                }
                let mut sync_hl = false;
                if let Some(clip) = &mut self.clip_reader {
                    // 以「正在展示的条目」为准，而不是目标 id：切条目期间
                    // clip.item 仍是上一篇，补丁回包不能提前把它换成新条目。
                    if clip.item.as_ref().is_some_and(|i| i.id == id) {
                        let prev_hl = clip
                            .item
                            .as_ref()
                            .map(|i| i.highlights.clone())
                            .unwrap_or_default();
                        sync_hl = prev_hl != item.highlights;
                        let mut next = item.clone();
                        // 阅读器会把正文里的远程图片补记进 failed_images；
                        // 回包只带核心层数据，这里重新补一次，避免提示条闪没。
                        // 用户已点 × 关闭过提示的条目不再补记。
                        if !next.failed_images_dismissed {
                            if let Some(md) = clip.markdown.as_deref() {
                                ui::reader_pane::record_remote_images(&mut next.failed_images, md);
                            }
                        }
                        clip.item = Some(next);
                    }
                }
                if sync_hl {
                    self.sync_clip_highlights(cx);
                }
                // 新增 / 修改 / 删除的批注实时推到 Quiet（异步，失败进待推队列）。
                self.maybe_queue_quiet_notes(&item, &prev_highlights, cx);
                self.refresh_stats();
                if self.edit_may_change_view() {
                    self.defer_query_after_exit();
                }
                self.refresh_clip_images_if_active(cx);
                // 跨窗实时同步：把落库后的权威条目快照广播给全部存活独立阅读窗。
                self.broadcast_reader_event(
                    ui::reader_popout::ReaderSyncEvent::ItemUpdated(
                        ui::reader_popout::ReaderItemDelta::from_item(&item),
                    ),
                    None,
                    cx,
                );
                cloud_note_local_change!(self, cx);
            }
            Err(e) => self.notify_important(
                "patch-failed",
                crate::i18n::t("修改未保存"),
                e,
                true,
                None,
            ),
        }
    }
}
