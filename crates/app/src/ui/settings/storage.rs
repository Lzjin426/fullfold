//! 「设置 → 存储与数据」：当前储存库、缓存占用与本地文件安心承诺。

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

    pub(super) fn render_settings_storage(&mut self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let s = SettingsStyle::for_palette(p.is_dark);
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
        let lib_root_click = lib_root.clone();

        // ---- 1. 当前储存库 ----
        let mut lib_ctl = h_flex().items_center().gap(px(6.));
        if lib_root.is_some() {
            lib_ctl = lib_ctl.child(
                small_button(&s, "set:store:open-lib", crate::i18n::t("打开位置"), open_lib_hover)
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
                ghost_button(&s, "set:store:rescan", crate::i18n::t("重新扫描"), rescan_hover)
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
                ghost_button(&s, "set:store:switch", crate::i18n::t("切换"), switch_hover)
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
        let lib_section = section(crate::i18n::t("当前储存库"), &s, vec![lib_row]);

        // ---- 2. 缓存与日志 ----
        let usage = self.cache_usage;
        let (usage_text, usage_detail) = match usage {
            Some(usage) if usage.total_bytes() > 0 => (
                video_intake::bytes_label(usage.total_bytes()),
                crate::i18n::tf("缩略图 {} · 索引 {}", &[("0", format!("{}", video_intake::bytes_label(usage.thumbs_bytes))), ("1", format!("{}", video_intake::bytes_label(usage.index_bytes)))]),
            ),
            Some(_) => (
                crate::i18n::t("暂无缓存").to_string(),
                crate::i18n::t("缩略图会随浏览自动重建，无需手动维护").to_string(),
            ),
            None => (
                if self.cache_pending {
                    crate::i18n::t("统计中…").to_string()
                } else {
                    crate::i18n::t("未统计").to_string()
                },
                crate::i18n::t("缩略图与索引都可以随时删掉重建").to_string(),
            ),
        };
        let clear_btn = if self.cache_pending {
            small_button(&s, "set:store:clear", crate::i18n::t("清理中…"), 0.)
        } else {
            small_button(
                &s,
                "set:store:clear",
                crate::i18n::t("清理"),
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
        let cache_ctl = h_flex()
            .items_center()
            .gap(px(10.))
            .child(
                div()
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(s.text2)
                    .child(usage_text),
            )
            .child(clear_btn);
        let cache_row = setting_row_custom(
            &s,
            row_info_lines(
                &s,
                crate::i18n::t("缩略图缓存"),
                [
                    usage_detail,
                    crate::i18n::t("仅清理可重建缩略图，绝不动原图与文章").to_string(),
                ],
            ),
            cache_ctl,
        );

        let logs_btn = ghost_button(&s, "set:store:logs", crate::i18n::t("打开日志文件夹"), logs_hover)
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("set:store:logs", if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.open_log_folder(cx);
            }));
        let logs_row = setting_row(&s, crate::i18n::t("诊断日志"), None, logs_btn);
        // 真实缓存占用条：仅按缩略图 / 索引实际字节比例分色，不用装饰数据。
        let mut cache_rows: Vec<Div> = Vec::new();
        if let Some(usage) = usage.filter(|u| u.total_bytes() > 0) {
            let total = usage.total_bytes().max(1) as f32;
            let thumbs = (usage.thumbs_bytes as f32 / total).clamp(0.0, 1.0);
            let bar = h_flex()
                .w_full()
                .h(px(6.))
                .rounded(px(3.))
                .overflow_hidden()
                .bg(s.hover)
                .child(div().h_full().w(relative(thumbs)).bg(ok_text(&s)))
                .child(div().h_full().flex_1().bg(s.text3));
            cache_rows.push(div().py(px(12.)).child(bar));
        }
        cache_rows.push(cache_row);
        cache_rows.push(logs_row);
        let cache_section = section(crate::i18n::t("缓存与日志"), &s, cache_rows);

        let promise = muted_note(
            &s,
            crate::i18n::t("剪藏文章、图片与批注都以普通文件保存在储存库文件夹里，随时可复制备份或整体带走。"),
        );

        v_flex()
            .gap(px(SECTION_GAP))
            .child(lib_section)
            .child(cache_section)
            .child(promise)
    }
}
