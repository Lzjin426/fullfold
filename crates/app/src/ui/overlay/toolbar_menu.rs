//! 按钮触发菜单统一读取本帧命中框；真正的右键菜单仍按指针定位。
use super::*;
use crate::ContextMenu;

pub(super) fn button_anchor(kind: &ContextMenuKind) -> Option<(&'static str, bool)> {
    use ContextMenuKind::*;
    match kind {
        ToolbarTrash => Some(("tb:empty-trash", false)),
        BatchMore => Some(("dock:batch:more", true)),
        ClipImageMore { .. } => Some(("clip-img:more", false)),
        AppleMore => Some(("apple:more", false)),
        QuietBatch { .. } => Some(("qg:batch-import", true)),
        DetailMore => Some(("detail:more", false)),
        _ => None,
    }
}

impl AppView {
    pub(crate) fn open_toolbar_menu(&mut self, kind: ContextMenuKind, cx: &mut Context<Self>) {
        let Some((key, _)) = button_anchor(&kind) else {
            return;
        };
        let Some(r) = self
            .navigation
            .tile_rects
            .get_visible(key, self.viewport_w, self.viewport_h)
        else {
            return;
        };
        self.show_context_menu(ContextMenu {
            kind,
            pos: point(px(r.x), px(r.bottom())),
        });
        cx.notify();
    }

    pub(super) fn build_toolbar_menu(
        &self,
        menu: &mut MenuPanel,
        kind: &ContextMenuKind,
        cx: &mut Context<Self>,
    ) {
        use ContextMenuKind::*;
        let p = self.palette;
        menu.block();
        let row = |key: &'static str, icon, text, danger, cx: &mut Context<Self>| {
            menu_item(
                key,
                icon,
                crate::i18n::t(text),
                None,
                danger,
                &p,
                self.hover_value(key),
                cx,
            )
        };
        match kind {
            ToolbarTrash => {
                menu.push(
                    row("toolbar:empty", IconName::Trash, "清空回收站…", true, cx).on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.close_context_menu();
                            this.open_confirm_empty_trash_dialog(cx);
                        }),
                    ),
                    menu_metrics::ROW_H,
                );
            }
            ClipImageMore { origin, gallery } => {
                if let Some(origin) = origin.clone() {
                    menu.push(
                        row(
                            "clip-img:open-origin",
                            IconName::ChevronLeft,
                            "回到原文",
                            false,
                            cx,
                        )
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, _, cx| {
                                this.close_context_menu();
                                this.clip_images.pending_open = Some(origin.clone());
                                cx.notify();
                            },
                        )),
                        menu_metrics::ROW_H,
                    );
                }
                if let Some(id) = gallery.clone() {
                    menu.push(
                        row(
                            "clip-img:show-gallery",
                            IconName::Images,
                            "在图库中查看",
                            false,
                            cx,
                        )
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, _, cx| {
                                this.close_context_menu();
                                this.leave_clip_images_view();
                                this.request_locate_gallery_item(id.clone(), cx);
                            },
                        )),
                        menu_metrics::ROW_H,
                    );
                }
            }
            BatchMore => {
                menu.push(
                    row("batch:copy", IconName::Copy, "复制", false, cx).on_click(cx.listener(
                        |this, _: &ClickEvent, _, cx| {
                            this.close_context_menu();
                            if this.batch_dock_visible() {
                                this.bg
                                    .send(Job::CopyItems(this.collection.selection.clone()));
                            }
                            cx.notify();
                        },
                    )),
                    menu_metrics::ROW_H,
                );
                menu.push(
                    row("batch:tags", IconName::Tag, "编辑标签", false, cx).on_click(cx.listener(
                        |this, _: &ClickEvent, window, cx| {
                            this.close_context_menu();
                            if this.batch_dock_visible() {
                                if let Some(r) = this.navigation.tile_rects.get_visible(
                                    "dock:batch:more",
                                    this.viewport_w,
                                    this.viewport_h,
                                ) {
                                    this.open_tag_popover(
                                        true,
                                        false,
                                        Some("dock:batch:more"),
                                        (r.x, r.y),
                                        window,
                                        cx,
                                    );
                                }
                            }
                        },
                    )),
                    menu_metrics::ROW_H,
                );
                menu.push(
                    row("batch:delete", IconName::Trash, "移入回收站", true, cx).on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.close_context_menu();
                            if this.batch_dock_visible() {
                                this.request_trash(this.collection.selection.clone(), cx);
                            }
                        }),
                    ),
                    menu_metrics::ROW_H,
                );
            }
            AppleMore => {
                menu.push(
                    row(
                        "apple:refresh",
                        IconName::RefreshCw,
                        "刷新外部仓库",
                        false,
                        cx,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.close_context_menu();
                        this.refresh_active_external(cx);
                    })),
                    menu_metrics::ROW_H,
                );
                let saver = self.settings.apple_photos_data_saver;
                menu.push(
                    row(
                        "apple:data-saver",
                        if saver {
                            IconName::Check
                        } else {
                            IconName::Download
                        },
                        "省流量",
                        false,
                        cx,
                    )
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            this.close_context_menu();
                            this.set_apple_photos_data_saver(!saver, cx);
                        },
                    )),
                    menu_metrics::ROW_H,
                );
            }
            _ => unreachable!(),
        }
    }
}
