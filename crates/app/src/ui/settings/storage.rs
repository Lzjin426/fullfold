//! 「设置 → 存储与数据」：当前资料库、外部图库入口、图库显示、真实磁盘占用、缓存清理与回收站。

use super::rows::*;
use super::*;
use crate::bg::Job;
use crate::video_intake;

impl AppView {
    /// 请求刷新缓存占用（进入存储页 / 清理完成后调用；重复请求合并）。
    pub(crate) fn request_cache_usage(&mut self, cx: &mut Context<Self>) {
        if self.cache_pending {
            return;
        }
        self.cache_pending = true;
        self.bg.send(Job::CacheUsage);
        cx.notify();
    }

    /// 请求刷新真实磁盘占用（后台只读遍历，上限截断，不阻塞 UI、不写库）。
    pub(crate) fn request_storage_usage(&mut self, cx: &mut Context<Self>) {
        if self.storage_pending {
            return;
        }
        self.storage_pending = true;
        self.bg.send(Job::StorageUsage);
        cx.notify();
    }

    /// 一键清理缩略图缓存：只删可重建的派生文件，绝不碰剪藏与图片原件。
    pub(crate) fn clear_thumb_cache(&mut self, cx: &mut Context<Self>) {
        if self.cache_pending {
            return;
        }
        self.cache_pending = true;
        // 清缓存前先撤销自动补图与在途本地缩略图，阻止迟到任务把旧图写回。
        self.quiet.apple.cancel_auto_requests();
        self.quiet.apple.invalidate_auto_failures();
        self.quiet.thumbs.cancel_inflight();
        // 删磁盘缓存前先停掉可能正在播放的独立/Apple 缓存视频，避免文件被抽走。
        self.stop_standalone_playback();
        self.bg.send(Job::ClearCache);
        cx.notify();
    }

    pub(super) fn render_settings_storage(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let s = SettingsStyle::dialog(p.is_dark);
        let lib_name = self
            .lib
            .as_ref()
            .map(|l| l.name.clone())
            .unwrap_or_else(|| crate::i18n::t("未打开储存库").to_string());
        let lib_root = self.lib.as_ref().map(|l| l.root.clone());
        let lib_root_display = lib_root
            .as_ref()
            .map(|r| r.display().to_string())
            .unwrap_or_else(|| crate::i18n::t("请选择或新建一个本地储存库").to_string());
        let open_lib_hover = self.hover_value("set:store:open-lib");
        let switch_hover = self.hover_value("set:store:switch");
        let rescan_hover = self.hover_value("set:store:rescan");
        let clear_hover = self.hover_value("set:store:clear");
        let logs_hover = self.hover_value("set:store:logs");
        let external_hover = self.hover_value("set:store:external");
        let lib_root_click = lib_root.clone();

        // ---- 1. 当前资料库 ----
        let mut lib_ctl = h_flex().items_center().gap(px(6.));
        if lib_root.is_some() {
            lib_ctl = lib_ctl.child(
                small_button(
                    &s,
                    "set:store:open-lib",
                    crate::i18n::t("打开位置"),
                    open_lib_hover,
                )
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("set:store:open-lib", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(move |_, _: &ClickEvent, _, _| {
                    if let Some(root) = &lib_root_click {
                        reveal_in_file_manager(root);
                    }
                })),
            );
        }
        lib_ctl = lib_ctl
            .child(
                ghost_button(
                    &s,
                    "set:store:rescan",
                    crate::i18n::t("重新扫描"),
                    rescan_hover,
                )
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("set:store:rescan", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.show_notice(crate::i18n::t("正在重新扫描储存库…").into());
                    this.bg.send(Job::Rescan);
                    cx.notify();
                })),
            )
            .child(
                small_button(
                    &s,
                    "set:store:switch",
                    crate::i18n::t("切换资料库"),
                    switch_hover,
                )
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("set:store:switch", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.close_settings(window, cx);
                    this.open_welcome(true);
                    cx.notify();
                })),
            );

        let lib_row = setting_row_custom(
            &s,
            app_row_info_icon(&s, IconName::HardDrive, lib_name, [lib_root_display]),
            lib_ctl,
        );
        let external_btn = small_button(
            &s,
            "set:store:external",
            crate::i18n::t("浏览所有来源"),
            external_hover,
        )
        .child(icon_el(IconName::ExternalLink, 11.5, s.text2))
        .on_hover(cx.listener(|this, h: &bool, _, cx| {
            this.set_hover_target("set:store:external", if *h { 1. } else { 0. });
            cx.notify();
        }))
        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
            this.close_settings(window, cx);
            this.open_external_add_menu_at(None, cx);
            cx.notify();
        }));
        let external_row = setting_row(
            &s,
            crate::i18n::t("外部图库"),
            Some(
                crate::i18n::t("Quiet、Obsidian、本机文件夹、Eagle 与 iCloud 照片（只读）")
                    .to_string(),
            ),
            external_btn,
        );
        let lib_section = section(
            crate::i18n::t("当前资料库"),
            &s,
            vec![lib_row, external_row],
        );

        // ---- 2. 图库显示：缩略图大小三档 + 侧栏显示标签 ----
        let scale = self.navigation.tile_scale;
        let active_size = if scale <= 187.0 {
            0usize
        } else if scale >= 248.0 {
            2
        } else {
            1
        };
        let mut size_seg = neutral_seg(&s);
        for (ix, (label, val, id)) in [
            (crate::i18n::t("小"), 160.0f32, "set:store:size-s"),
            (crate::i18n::t("中"), 215.0f32, "set:store:size-m"),
            (crate::i18n::t("大"), 280.0f32, "set:store:size-l"),
        ]
        .into_iter()
        .enumerate()
        {
            let active = active_size == ix;
            let hover = self.hover_value(id);
            size_seg = size_seg.child(
                neutral_seg_option(&s, id, label, active, hover)
                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                        this.set_hover_target(id, if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.set_tile_scale_value(val, cx);
                        cx.notify();
                    })),
            );
        }
        let size_row = setting_row(&s, crate::i18n::t("缩略图大小"), None, size_seg);

        let labels_on = self.settings.sidebar_show_tags;
        let labels_row = setting_row_clickable(
            &s,
            "set:store:labels",
            crate::i18n::t("侧栏显示标签"),
            Some(crate::i18n::t("关闭仅收起侧栏标签分组，标签数据不删除").to_string()),
            ink_switch(&s, labels_on),
        )
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.settings.sidebar_show_tags = !this.settings.sidebar_show_tags;
            this.save_preferences();
            cx.notify();
        }));
        let display_section = section(
            crate::i18n::t("图库显示"),
            &s,
            vec![size_row, div().child(labels_row)],
        );

        // ---- 3. 磁盘空间（真实只读统计） ----
        let usage = self.cache_usage;
        let storage = self.storage_usage;
        let mut space_rows: Vec<Div> = Vec::new();
        match storage {
            Some(st) if st.total_bytes() > 0 => {
                let total = st.total_bytes();
                let frac = |bytes: u64| (bytes as f32 / total as f32).clamp(0.0, 1.0);
                let mut bar = h_flex()
                    .w_full()
                    .h(px(7.))
                    .rounded(px(4.))
                    .overflow_hidden()
                    .bg(s.hover);
                for (bytes, color) in [
                    (st.images_bytes, p.accent),
                    (st.clips_bytes, hsla(38. / 360., 0.86, 0.55, 1.0)),
                    (st.cache_bytes, s.ok_dot),
                    (st.other_bytes, s.text3),
                ] {
                    if bytes > 0 {
                        bar = bar.child(div().h_full().w(relative(frac(bytes))).bg(color));
                    }
                }
                let legend = |label: String, bytes: u64, color: Hsla| {
                    h_flex()
                        .items_center()
                        .gap(px(5.))
                        .child(div().w(px(6.)).h(px(6.)).rounded(px(3.)).bg(color))
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(s.text2)
                                .child(format!("{label} {}", video_intake::bytes_label(bytes))),
                        )
                };
                space_rows.push(
                    v_flex()
                        .py(px(12.))
                        .gap(px(8.))
                        .child(
                            div()
                                .text_size(px(15.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(s.text_strong)
                                .child(video_intake::bytes_label(total)),
                        )
                        .child(bar)
                        .child(
                            h_flex()
                                .flex_wrap()
                                .gap(px(14.))
                                .child(legend(
                                    crate::i18n::t("图片").to_string(),
                                    st.images_bytes,
                                    p.accent,
                                ))
                                .child(legend(
                                    crate::i18n::t("剪藏").to_string(),
                                    st.clips_bytes,
                                    hsla(38. / 360., 0.86, 0.55, 1.0),
                                ))
                                .child(legend(
                                    crate::i18n::t("缓存").to_string(),
                                    st.cache_bytes,
                                    s.ok_dot,
                                ))
                                .when(st.other_bytes > 0, |row| {
                                    row.child(legend(
                                        crate::i18n::t("其余").to_string(),
                                        st.other_bytes,
                                        s.text3,
                                    ))
                                }),
                        ),
                );
            }
            _ => {
                let text = if self.storage_pending {
                    crate::i18n::t("正在统计磁盘占用…")
                } else {
                    crate::i18n::t("暂无可统计的占用")
                };
                space_rows.push(
                    v_flex()
                        .py(px(12.))
                        .gap(px(4.))
                        .child(
                            div()
                                .text_size(px(13.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(s.text2)
                                .child(text),
                        )
                        .child(muted_note(
                            &s,
                            crate::i18n::t("只读统计本地文件大小，不上传、不修改任何内容"),
                        )),
                );
            }
        }

        let (cache_text, cache_detail) = match usage {
            Some(u) if u.total_bytes() > 0 => (
                format!(
                    "{} · {}",
                    crate::i18n::t("缩略图缓存"),
                    video_intake::bytes_label(u.total_bytes())
                ),
                crate::i18n::t("不会删除原始图片").to_string(),
            ),
            Some(_) => (
                crate::i18n::t("缩略图缓存").to_string(),
                crate::i18n::t("暂无缓存，缩略图会随浏览自动重建").to_string(),
            ),
            None => (
                crate::i18n::t("缩略图缓存").to_string(),
                if self.cache_pending {
                    crate::i18n::t("统计中…").to_string()
                } else {
                    crate::i18n::t("不会删除原始图片").to_string()
                },
            ),
        };
        let clear_btn = if self.cache_pending {
            small_button(&s, "set:store:clear", crate::i18n::t("清理中…"), 0.)
        } else {
            small_button(
                &s,
                "set:store:clear",
                crate::i18n::t("清理缓存"),
                clear_hover,
            )
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("set:store:clear", if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.clear_thumb_cache(cx);
            }))
        };
        let cache_row = setting_row_custom(
            &s,
            row_info_lines(&s, cache_text, [cache_detail]),
            clear_btn,
        );
        let trash_count = self.collection.counts.trashed;
        let trash_hover = self.hover_value("set:store:trash");
        let trash_btn = small_button(
            &s,
            "set:store:trash",
            crate::i18n::tf("查看 ({})", &[("0", format!("{}", trash_count))]),
            trash_hover,
        )
        .on_hover(cx.listener(|this, h: &bool, _, cx| {
            this.set_hover_target("set:store:trash", if *h { 1. } else { 0. });
            cx.notify();
        }))
        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
            this.close_settings(window, cx);
            this.set_nav(crate::NavSel::Trash, window, cx);
            cx.notify();
        }));
        let trash_row = setting_row(
            &s,
            crate::i18n::t("回收站"),
            Some(crate::i18n::t("可恢复已移入回收站的内容").to_string()),
            trash_btn,
        );
        space_rows.push(cache_row);
        space_rows.push(trash_row);

        let logs_btn = ghost_button(
            &s,
            "set:store:logs",
            crate::i18n::t("打开日志文件夹"),
            logs_hover,
        )
        .on_hover(cx.listener(|this, h: &bool, _, cx| {
            this.set_hover_target("set:store:logs", if *h { 1. } else { 0. });
            cx.notify();
        }))
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.open_log_folder(cx);
        }));
        space_rows.push(setting_row(&s, crate::i18n::t("诊断日志"), None, logs_btn));
        let space_section = section(crate::i18n::t("磁盘空间"), &s, space_rows);

        let promise = muted_note(
            &s,
            crate::i18n::t(
                "剪藏文章、图片与批注都以普通文件保存在储存库文件夹里，随时可复制备份或整体带走。",
            ),
        );

        v_flex()
            .gap(px(SECTION_GAP))
            .child(lib_section)
            .child(display_section)
            .child(space_section)
            .child(promise)
    }
}
