//! 搜索预览的 V9 协调层：托盘高度/来源行摆放同步、真实详情身份保护、评分与出处展示。

use super::*;
use super::grid::single_line_text;
use crate::api::{Item, ItemId, ItemSourceRef, ItemSummary};
use crate::bg::Job;
use crate::palette::hex_to_hsla;
use crate::state::clip_images::SourceCacheEntry;

/// 旧空出处结果只在来源快照发生变化时失效；错误保留给原地重试，避免每帧重复请求。
pub(crate) fn preview_sources_result_stale(entry: &SourceCacheEntry, sources: &[ItemSourceRef]) -> bool {
    matches!(entry.result, Some(Ok(ref list)) if list.is_empty())
        && entry
            .source_key
            .as_deref()
            .is_some_and(|key| key != sources)
}

/// 预览评分唯一判定：仅内部图片显示，乐观值优先、封顶 5 星，外部只读图不显示。
pub(crate) fn preview_rating_value(
    item: &ItemSummary,
    detail: &Item,
    displayed: Option<u8>,
) -> Option<u8> {
    if item.kind != ItemKind::Image || item.origin.is_some() || detail.kind != ItemKind::Image {
        return None;
    }
    Some(displayed.unwrap_or(detail.rating).min(5))
}

impl AppView {
    /// 异步详情回包：库代次、请求号与条目 ID 全匹配才写入当前面板；跨库同 ID 或迟到回包直接丢弃。
    pub(crate) fn apply_search_preview_detail(
        &mut self,
        id: ItemId,
        library_gen: u64,
        request_id: u64,
        result: std::result::Result<Item, String>,
        cx: &mut Context<Self>,
    ) {
        if library_gen != self.clip_library_gen() {
            return;
        }
        let Some(root) = self.lib.as_ref().map(|l| l.root.clone()) else {
            return;
        };
        let Some(panel) = self.navigation.search_panel.as_mut() else {
            return;
        };
        let valid_ok = matches!(&result, Ok(item) if item.id == id);
        if !panel
            .v3
            .settle_preview_detail_response(library_gen, request_id, &id, valid_ok)
        {
            return;
        }
        if let Ok(item) = result {
            if item.id == id {
                panel.v3.preview_detail = Some((root, item));
            }
        }
        cx.notify();
    }

    /// 按需异步加载当前预览条目的完整 `Item`（文件夹 / 批注 / 视频等真实字段）。
    /// 每次请求带库代次、递增请求号与条目身份，切库或清空面板后旧失败记录一起作废并可重发。
    pub(super) fn preview_detail_for(&mut self, id: &ItemId) -> Option<Item> {
        if let Some((sel_id, it, _)) = &self.collection.sel_item {
            if sel_id == id {
                return Some(it.clone());
            }
        }
        let cur_root = self.lib.as_ref().map(|l| l.root.clone());
        if let Some(panel) = self.navigation.search_panel.as_ref() {
            if let (Some(root), Some((croot, it))) = (&cur_root, &panel.v3.preview_detail) {
                if croot == root && &it.id == id {
                    return Some(it.clone());
                }
            }
        }
        let Some(_root) = cur_root else {
            return None;
        };
        let library_gen = self.clip_library_gen();
        let next_request = self.clip_images.source_seq.wrapping_add(1).max(1);
        let mut should_send = false;
        if let Some(panel) = self.navigation.search_panel.as_mut() {
            if panel
                .v3
                .begin_preview_detail_request(library_gen, next_request, id)
            {
                self.clip_images.source_seq = next_request;
                should_send = true;
            }
        }
        if should_send {
            self.bg.send(Job::SearchPreviewDetail {
                id: id.clone(),
                library_gen,
                request_id: next_request,
            });
        }
        None
    }

    /// 内部图片的真实星级（评分 0 显示未评分，不猜测外部只读图或未加载详情）。
    fn render_preview_rating_inline(&self, item: &ItemSummary, detail: &Item) -> Option<Div> {
        let rating = preview_rating_value(item, detail, self.displayed_rating(&item.id))?;
        let p = self.palette;
        let gold = hex_to_hsla("#F5A623");
        let mut stars = h_flex().gap(px(2.)).items_center();
        for star in 1..=5u8 {
            let active = star <= rating;
            stars = stars.child(icon_el(
                if active { IconName::StarFill } else { IconName::Star },
                12.5,
                if active { gold } else { p.text_tertiary },
            ));
        }
        let status = if rating > 0 {
            crate::i18n::tf("{value} 星", &[("value", format!("{rating}"))])
        } else {
            crate::i18n::t("未评分").to_string()
        };
        Some(
            h_flex()
                .gap(px(6.))
                .items_center()
                .child(div().text_size(px(11.)).text_color(p.text_tertiary).child(crate::i18n::t("评分")))
                .child(stars)
                .child(div().text_size(px(10.5)).text_color(p.text_tertiary).child(status)),
        )
    }

    /// 第四稿精修：评分与所属文件夹路径同行展示；外部只读图不显示评分，文件夹仍可点击跳转。
    pub(super) fn render_preview_rating_and_folders(
        &self,
        item: &ItemSummary,
        detail: &Item,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let rating = self.render_preview_rating_inline(item, detail);
        let folders = self.render_preview_folders(detail, cx);
        if rating.is_none() && folders.is_none() {
            return None;
        }
        let mut row = h_flex()
            .w_full()
            .pt(px(4.))
            .gap(px(10.))
            .items_center()
            .flex_wrap();
        if let Some(rating) = rating {
            row = row.child(rating);
        }
        if let Some(folders) = folders {
            row = row.child(folders);
        }
        Some(row)
    }

    /// 预览专用出处请求：记录发起时的来源快照，来源变化后旧空结果可失效重发。
    fn request_preview_item_sources(
        &mut self,
        item_id: &ItemId,
        sources: &[ItemSourceRef],
        cx: &mut Context<Self>,
    ) {
        let source_seq = self.clip_images.begin_source_request(item_id);
        if let Some(entry) = self.clip_images.sources.get_mut(item_id) {
            entry.source_key = Some(sources.to_vec());
        }
        if self.fake_backend || cfg!(target_family = "wasm") {
            self.clip_images
                .apply_source_result(item_id, source_seq, Ok(Vec::new()));
            cx.notify();
            return;
        }
        self.bg.send(Job::ItemSources {
            library_gen: self.clip_library_gen(),
            item_id: item_id.clone(),
            source_seq,
        });
        cx.notify();
    }

    /// 内部图片的真实出处：复用 `clip_images.sources` 异步缓存与同库核心校验；外部只读图与空出处不占位。
    pub(super) fn render_preview_sources(&mut self, detail: &Item, cx: &mut Context<Self>) -> Option<Div> {
        if detail.kind != ItemKind::Image || detail.sources.is_empty() {
            return None;
        }
        let stale = self
            .clip_images
            .sources
            .get(&detail.id)
            .is_some_and(|entry| preview_sources_result_stale(entry, &detail.sources));
        if !self.clip_images.sources.contains_key(&detail.id) || stale {
            self.request_preview_item_sources(&detail.id, &detail.sources, cx);
        }
        let entry = self.clip_images.sources.get(&detail.id)?.clone();
        let p = self.palette;
        let mut col = v_flex()
            .w_full()
            .pt(px(4.))
            .gap(px(4.))
            .border_t_1()
            .border_color(p.divider);
        let mut head = h_flex()
            .w_full()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_size(px(11.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.text_tertiary)
                    .child(crate::i18n::t("出处")),
            );
        if let Some(Ok(list)) = &entry.result {
            head = head.child(
                div()
                    .text_size(px(10.5))
                    .text_color(p.text_tertiary)
                    .child(crate::i18n::tf(
                        "出现于 {count} 篇剪藏",
                        &[("count", format!("{}", list.len()))],
                    )),
            );
        }
        col = col.child(head);
        match entry.result {
            None => {
                col = col.child(
                    div()
                        .text_size(px(11.))
                        .text_color(p.text_tertiary)
                        .child(crate::i18n::t("正在读取出处…")),
                );
            }
            Some(Err(err)) => {
                let retry_key = format!("sp:v3:src-retry:{}", detail.id);
                let hover = self.hover_value(&retry_key);
                let hover_key = retry_key.clone();
                let id_c = detail.id.clone();
                let sources_c = detail.sources.clone();
                col = col.child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .text_size(px(11.))
                                .line_height(relative(1.5))
                                .text_color(p.danger)
                                .child(crate::error_copy::humanize(&err)),
                        )
                        .child(
                            crate::ui::widgets::text_button(
                                &p,
                                &retry_key,
                                crate::ui::widgets::TextButtonKind::Secondary,
                                hover,
                            )
                            .flex_shrink_0()
                            .h(px(22.))
                            .px(px(8.))
                            .text_size(px(11.))
                            .cursor_pointer()
                            .child(crate::i18n::t("重试"))
                            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                                this.set_hover_target(&hover_key, if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.request_preview_item_sources(&id_c, &sources_c, cx);
                            })),
                        ),
                );
            }
            Some(Ok(list)) if list.is_empty() => {
                col = col.child(
                    div()
                        .text_size(px(11.))
                        .text_color(p.text_tertiary)
                        .child(crate::i18n::t("原剪藏已删除，或出处不属于当前资料库")),
                );
            }
            Some(Ok(list)) => {
                for source in list {
                    let article_id = source.article_id.clone();
                    let dest = source.dest.clone();
                    let mut meta: Vec<String> = Vec::new();
                    if let Some(site) = crate::site_name(source.source_url.as_deref()) {
                        meta.push(site);
                    }
                    if let Some(author) = source
                        .author
                        .as_deref()
                        .map(str::trim)
                        .filter(|a| !a.is_empty())
                    {
                        meta.push(author.to_string());
                    }
                    meta.push(crate::i18n::tf(
                        "第 {index} / {total} 张",
                        &[
                            ("index", format!("{}", source.index)),
                            ("total", format!("{}", source.total)),
                        ],
                    ));
                    col = col.child(
                        h_flex()
                            .id(SharedString::from(format!("sp:v3:src:{}:{}", source.article_id, source.dest)))
                            .w_full()
                            .px(px(8.))
                            .py(px(6.))
                            .gap(px(6.))
                            .rounded(px(7.))
                            .bg(p.canvas)
                            .border_1()
                            .border_color(p.divider)
                            .items_center()
                            .cursor_pointer()
                            .hover(|h| h.bg(p.hover))
                            .child(icon_el(IconName::BookOpen, 12.5, p.text_tertiary))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .text_color(p.text)
                                            .whitespace_nowrap()
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .child(single_line_text(&source.article_title).into_owned()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(p.text_tertiary)
                                            .whitespace_nowrap()
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .child(single_line_text(&meta.join(" · ")).into_owned()),
                                    ),
                            )
                            .child(icon_el(IconName::ChevronRight, 12., p.text_tertiary))
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.close_search_panel(window, cx);
                                this.open_clip_image_at(article_id.clone(), dest.clone(), window, cx);
                            })),
                    );
                }
            }
        }
        Some(col)
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::ResolvedItemSource;

    fn source_ref(dest: &str) -> ItemSourceRef {
        ItemSourceRef {
            library_id: "lib-a".into(),
            article_id: "article-1".into(),
            dest: dest.into(),
        }
    }

    fn cache_entry(
        result: Option<std::result::Result<Vec<ResolvedItemSource>, String>>,
        source_key: Option<Vec<ItemSourceRef>>,
    ) -> SourceCacheEntry {
        SourceCacheEntry {
            seq: 1,
            result,
            source_key,
        }
    }

    fn source_row() -> ResolvedItemSource {
        ResolvedItemSource {
            article_id: "article-1".into(),
            dest: "files/inline/a.png".into(),
            article_title: "示例".into(),
            author: None,
            source_url: None,
            added_at: 0,
            published_at: None,
            index: 1,
            total: 1,
            file_path: None,
        }
    }

    fn summary(kind: ItemKind, external: bool) -> ItemSummary {
        ItemSummary {
            id: "item-1".into(),
            title: "示例".into(),
            kind,
            ext: "png".into(),
            width: 10,
            height: 10,
            bytes: 1,
            added_at: 0,
            favorite: false,
            tags: Vec::new(),
            palette: Vec::new(),
            source_url: None,
            author: None,
            excerpt: None,
            reading_min: 0,
            duration_ms: 0,
            expected_bytes: None,
            read: true,
            highlight_count: 0,
            has_cover: false,
            platform: None,
            video_ready: false,
            site_icon: None,
            rating: 0,
            origin: external.then(|| crate::api::ExternalItemOrigin {
                source: crate::api::ItemSourceKind::Quiet,
                repo_id: "repo".into(),
                repo_name: "Quiet".into(),
                source_id: "fes_1".into(),
                root: "/ext".into(),
                rel: "a.png".into(),
                folder: ".assets".into(),
            }),
            is_live_photo: false,
            live_photo_video: None,
        }
    }

    fn detail(kind: ItemKind, rating: u8) -> Item {
        Item {
            id: "item-1".into(),
            title: "示例".into(),
            note: String::new(),
            tags: Vec::new(),
            folders: Vec::new(),
            favorite: false,
            kind,
            status: crate::api::ItemStatus::Inbox,
            added_at: 0,
            original_filename: "example.png".into(),
            ext: "png".into(),
            bytes: 0,
            width: 4,
            height: 3,
            sha256: String::new(),
            palette: Vec::new(),
            source_path: None,
            source_url: None,
            source_open_url: None,
            author: None,
            published_at: None,
            excerpt: None,
            reading_min: 0,
            duration_ms: 0,
            expected_bytes: None,
            platform: None,
            video_file: None,
            videos: Vec::new(),
            cover: None,
            inline_images: Vec::new(),
            image_widths: Default::default(),
            site_icon: None,
            author_avatar: None,
            render: None,
            read: true,
            read_progress: 0.0,
            highlights: Vec::new(),
            image_notes: Vec::new(),
            video_notes: Vec::new(),
            failed_images: Vec::new(),
            failed_images_dismissed: false,
            deleted_at: None,
            quiet_doc: None,
            rating,
            sources: Vec::new(),
            template: None,
            chat: None,
            is_live_photo: false,
            live_photo_video: None,
        }
    }

    #[::core::prelude::v1::test]
    fn empty_sources_stale_only_after_snapshot_changes_and_errors_wait_for_retry() {
        let old = vec![source_ref("files/inline/a.png")];
        let new = vec![source_ref("files/inline/b.png")];
        let empty = cache_entry(Some(Ok(Vec::new())), Some(old.clone()));
        assert!(!preview_sources_result_stale(&empty, &old));
        assert!(
            preview_sources_result_stale(&empty, &new),
            "同一条目来源已变化时，旧空出处结果必须失效重查"
        );
        let filled = cache_entry(Some(Ok(vec![source_row()])), Some(old.clone()));
        assert!(!preview_sources_result_stale(&filled, &new));
        let failed = cache_entry(Some(Err("读取失败".into())), Some(old.clone()));
        assert!(!preview_sources_result_stale(&failed, &new), "错误保留原地重试，不自动每帧请求");
        let loading = cache_entry(None, Some(old));
        assert!(!preview_sources_result_stale(&loading, &new), "在途请求不得每帧重发");
        let untracked = cache_entry(Some(Ok(Vec::new())), None);
        assert!(!preview_sources_result_stale(&untracked, &new));
    }

    #[::core::prelude::v1::test]
    fn preview_rating_only_for_internal_images_and_prefers_optimistic_value() {
        let img = detail(ItemKind::Image, 3);
        assert_eq!(preview_rating_value(&summary(ItemKind::Image, false), &img, None), Some(3));
        assert_eq!(preview_rating_value(&summary(ItemKind::Image, false), &img, Some(5)), Some(5));
        assert_eq!(preview_rating_value(&summary(ItemKind::Image, false), &img, Some(9)), Some(5));
        assert_eq!(
            preview_rating_value(&summary(ItemKind::Image, true), &img, None),
            None,
            "外部只读图不显示评分"
        );
        assert_eq!(
            preview_rating_value(&summary(ItemKind::Article, false), &detail(ItemKind::Article, 4), None),
            None,
            "非图片不显示评分"
        );
    }
}
