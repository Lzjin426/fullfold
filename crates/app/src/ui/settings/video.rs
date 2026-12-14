//! 设置 → 高级：视频下载引擎卡片。

use super::*;

use fullfold_core::video::{EngineTool, InstalledKind};

impl AppView {

    /// 设置 → 高级：「视频下载引擎」卡（检测 / 引导安装 / 本地导入 / 路径状态）。
    ///
    /// 进入页面检测一次，安装进度由后台消息就地更新；全程无轮询。
    pub(super) fn render_video_engines_card(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let green = hsla(142. / 360., 0.65, 0.45, 1.);
        let green_text = if p.is_dark {
            hsla(142. / 360., 0.55, 0.56, 1.)
        } else {
            hsla(142. / 360., 0.65, 0.36, 1.)
        };
        let install_ui = self
            .video
            .install
            .as_ref()
            .map(|ui| (ui.tool, ui.stage, ui.downloaded, ui.total, ui.cancelling));
        let detect_hover = self.hover_value("set:conn:vg-recheck");
        let open_hover = self.hover_value("set:conn:vg-open");

        let mut card = v_flex()
            .rounded(px(crate::palette::RADIUS_CARD))
            .bg(p.subtle)
            .border_1()
            .border_color(p.divider)
            .p(px(12.))
            .gap(px(8.))
            .child(
                v_flex()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.text)
                            .child("视频下载引擎（yt-dlp / ffmpeg）"),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(p.text_tertiary)
                            .child("手动下载剪藏视频时使用：优先复用本机已安装的版本，也可一键安装或从本地文件导入。"),
                    ),
            );

        match self.video.engines.clone() {
            None => {
                card = card.child(
                    div()
                        .text_size(px(11.5))
                        .text_color(p.text_tertiary)
                        .child("正在检测引擎安装状态…"),
                );
            }
            Some(Err(error)) => {
                card = card.child(
                    h_flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .text_size(px(11.5))
                                .text_color(p.danger)
                                .child(format!("检测失败：{error}")),
                        )
                        .child(
                            div()
                                .id("set:conn:vg-recheck")
                                .h(px(24.))
                                .px(px(8.))
                                .rounded(px(crate::palette::RADIUS_CONTROL))
                                .bg(if detect_hover > 0.01 { p.hover } else { transparent() })
                                .flex()
                                .items_center()
                                .cursor_pointer()
                                .text_size(px(11.))
                                .text_color(p.text_secondary)
                                .child("重新检测")
                                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                    this.set_hover_target(
                                        "set:conn:vg-recheck",
                                        if *h { 1. } else { 0. },
                                    );
                                    cx.notify();
                                }))
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.request_video_engines_status();
                                    cx.notify();
                                })),
                        ),
                );
            }
            Some(Ok(report)) => {
                for (index, row) in report.rows.iter().enumerate() {
                    if index > 0 {
                        card = card.child(sep(&p));
                    }
                    let installing = install_ui.filter(|(tool, ..)| *tool == row.tool);
                    let other_installing = install_ui.is_some() && installing.is_none();
                    let status = if let Some((_, stage, downloaded, total, cancelling)) = installing {
                        if cancelling {
                            "正在取消…".to_string()
                        } else {
                            match stage {
                                "verify" => "校验文件完整性…".to_string(),
                                "extract" => "解压中…".to_string(),
                                "retry" => "网络重试中…".to_string(),
                                _ => match total.filter(|total| *total > 0) {
                                    Some(total) => format!(
                                        "下载中 {} / {}",
                                        crate::video_intake::bytes_label(downloaded),
                                        crate::video_intake::bytes_label(total)
                                    ),
                                    None => format!(
                                        "下载中 {}",
                                        crate::video_intake::bytes_label(downloaded)
                                    ),
                                },
                            }
                        }
                    } else if row.installed {
                        let version = row
                            .version
                            .as_deref()
                            .map(|version| format!(" · v{version}"))
                            .unwrap_or_default();
                        match row.kind {
                            Some(InstalledKind::Imported) => {
                                format!("已导入本地版本{version}")
                            }
                            _ => format!("已安装{version}"),
                        }
                    } else if row.system_path.is_some() {
                        "已找到本机版本，可直接使用".to_string()
                    } else {
                        let size = row
                            .bytes
                            .map(crate::video_intake::bytes_label)
                            .map(|size| format!(" · 约 {size}"))
                            .unwrap_or_default();
                        let version = row
                            .version
                            .as_deref()
                            .map(|version| format!(" · v{version}"))
                            .unwrap_or_default();
                        format!("未安装{version}{size}")
                    };
                    let path_text = row
                        .path
                        .as_ref()
                        .or(row.system_path.as_ref())
                        .map(|path| path.display().to_string());
                    let mut action = h_flex().flex_shrink_0().items_center().gap(px(6.));
                    if let Some((_, stage, downloaded, total, cancelling)) = installing {
                        if !cancelling {
                            let cancel_hover = self.hover_value("set:conn:vg-cancel");
                            action = action.child(
                                div()
                                    .id("set:conn:vg-cancel")
                                    .h(px(26.))
                                    .px(px(9.))
                                    .rounded(px(crate::palette::RADIUS_CONTROL))
                                    .bg(if cancel_hover > 0.01 {
                                        p.hover
                                    } else {
                                        transparent()
                                    })
                                    .flex()
                                    .items_center()
                                    .cursor_pointer()
                                    .text_size(px(11.))
                                    .text_color(p.text_secondary)
                                    .child("取消")
                                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                        this.set_hover_target(
                                            "set:conn:vg-cancel",
                                            if *h { 1. } else { 0. },
                                        );
                                        cx.notify();
                                    }))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.cancel_video_engine_install(cx);
                                    })),
                            );
                        }
                        if stage == "download"
                            && let Some(total) = total.filter(|total| *total > 0)
                        {
                            let percent = (downloaded.saturating_mul(100) / total).min(100);
                            action = action.child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(p.text_tertiary)
                                    .child(format!("{percent}%")),
                            );
                        }
                    } else if other_installing {
                        action = action.child(
                            div()
                                .text_size(px(10.5))
                                .text_color(p.text_tertiary)
                                .child("等待其它引擎"),
                        );
                    } else if !row.installed && row.system_path.is_none() {
                        let tool = row.tool;
                        let button_hover = self.hover_value(match tool {
                            EngineTool::YtDlp => "set:conn:vg-install-yt",
                            EngineTool::Ffmpeg => "set:conn:vg-install-ff",
                        });
                        let key = match tool {
                            EngineTool::YtDlp => "set:conn:vg-install-yt",
                            EngineTool::Ffmpeg => "set:conn:vg-install-ff",
                        };
                        action = action.child(
                            div()
                                .id(key)
                                .h(px(28.))
                                .px(px(11.))
                                .rounded(px(crate::palette::RADIUS_CONTROL))
                                .bg(if button_hover > 0.01 { p.active } else { p.raised })
                                .border_1()
                                .border_color(p.border)
                                .flex()
                                .items_center()
                                .cursor_pointer()
                                .text_size(px(12.))
                                .text_color(p.text)
                                .child("安装")
                                .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                                    this.set_hover_target(key, if *h { 1. } else { 0. });
                                    cx.notify();
                                }))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.start_video_engine_install(tool, cx);
                                })),
                        );
                        // 两个引擎行同帧渲染：导入按钮的 ID 必须按工具区分，
                        // 否则同帧 ID 冲突会让悬停态在两行之间联动。
                        let import_key = match tool {
                            EngineTool::YtDlp => "set:conn:vg-import-yt",
                            EngineTool::Ffmpeg => "set:conn:vg-import-ff",
                        };
                        let import_hover = self.hover_value(import_key);
                        action = action.child(
                            div()
                                .id(import_key)
                                .h(px(28.))
                                .px(px(11.))
                                .rounded(px(crate::palette::RADIUS_CONTROL))
                                .bg(if import_hover > 0.01 {
                                    p.active
                                } else {
                                    transparent()
                                })
                                .flex()
                                .items_center()
                                .cursor_pointer()
                                .text_size(px(11.5))
                                .text_color(p.text_secondary)
                                .child(if self.video.importing {
                                    "导入中…"
                                } else {
                                    "从本地文件导入"
                                })
                                .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                                    this.set_hover_target(import_key, if *h { 1. } else { 0. });
                                    cx.notify();
                                }))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.start_video_engine_import(tool, cx);
                                })),
                        );
                    }
                    let mut row_el = h_flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w(px(0.))
                                .gap(px(2.))
                                .child(
                                    h_flex()
                                        .items_center()
                                        .gap(px(7.))
                                        .flex_1()
                                        .min_w(px(0.))
                                        .child(
                                            div()
                                                .w(px(7.))
                                                .h(px(7.))
                                                .flex_shrink_0()
                                                .rounded(px(4.))
                                                .bg(if row.installed || row.system_path.is_some() {
                                                    green
                                                } else {
                                                    p.border
                                                }),
                                        )
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .text_size(px(11.5))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(p.text)
                                                .child(row.tool.label()),
                                        )
                                        .child(
                                            // 长版本号 / 路径说明只在本行内省略，绝不吃进右侧按钮区。
                                            div()
                                                .flex_1()
                                                .min_w(px(0.))
                                                .overflow_hidden()
                                                .whitespace_nowrap()
                                                .text_ellipsis()
                                                .text_size(px(10.5))
                                                .text_color(
                                                    if row.installed || row.system_path.is_some() {
                                                        green_text
                                                    } else {
                                                        p.text_secondary
                                                    },
                                                )
                                                .child(status),
                                        ),
                                )
                                .when_some(path_text, |d, path| {
                                    d.child(
                                        div()
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .whitespace_nowrap()
                                            .text_size(px(10.))
                                            .text_color(p.text_tertiary)
                                            .child(path),
                                    )
                                }),
                        )
                        .child(action);
                    card = card.child(row_el);
                    if let Some((_, stage, downloaded, total, cancelling)) = installing
                        && stage == "download"
                        && !cancelling
                        && let Some(total) = total.filter(|total| *total > 0)
                    {
                        card = card.child(
                            div()
                                .w_full()
                                .h(px(2.))
                                .rounded(px(1.))
                                .bg(p.hover)
                                .child(
                                    div()
                                        .h(px(2.))
                                        .rounded(px(1.))
                                        .w(relative(
                                            (downloaded.min(total) as f32 / total as f32)
                                                .clamp(0.0, 1.0),
                                        ))
                                        .bg(p.accent),
                                ),
                        );
                    }
                }

                // 失败原因持久留在卡片下方（直到重试成功），带一键重试。
                if let Some(error) = self.video.install_error.clone() {
                    let retry_hover = self.hover_value("set:conn:vg-retry");
                    card = card.child(
                        v_flex()
                            .gap(px(6.))
                            .p(px(8.))
                            .rounded(px(6.))
                            .bg(alpha_mul(p.danger, if p.is_dark { 0.14 } else { 0.08 }))
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .line_height(relative(1.45))
                                    .text_color(p.danger)
                                    .child(error),
                            )
                            .child(
                                div()
                                    .id("set:conn:vg-retry")
                                    .h(px(28.))
                                    .px(px(11.))
                                    .rounded(px(crate::palette::RADIUS_CONTROL))
                                    .bg(if retry_hover > 0.01 {
                                        p.active
                                    } else {
                                        p.raised
                                    })
                                    .border_1()
                                    .border_color(p.border)
                                    .flex()
                                    .items_center()
                                    .cursor_pointer()
                                    .text_size(px(12.))
                                    .text_color(p.text)
                                    .child("一键重试")
                                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                        this.set_hover_target(
                                            "set:conn:vg-retry",
                                            if *h { 1. } else { 0. },
                                        );
                                        cx.notify();
                                    }))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        // 重试「上次操作过的那个工具」：优先失败行进度的工具，
                                        // 其次第一个缺失的引擎。
                                        let tool = this
                                            .video
                                            .install
                                            .as_ref()
                                            .map(|ui| ui.tool)
                                            .or_else(|| {
                                                this.video.engines.as_ref().and_then(|report| {
                                                    report.as_ref().ok().and_then(|report| {
                                                        report
                                                            .rows
                                                            .iter()
                                                            .find(|row| {
                                                                !row.installed
                                                                    && row.system_path.is_none()
                                                            })
                                                            .map(|row| row.tool)
                                                    })
                                                })
                                            })
                                            .unwrap_or(EngineTool::YtDlp);
                                        this.start_video_engine_install(tool, cx);
                                    })),
                            ),
                    );
                }

                card = card.child(sep(&p)).child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .overflow_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .text_size(px(10.))
                                .text_color(p.text_tertiary)
                                .child(format!("引擎目录：{}", report.dir.display())),
                        )
                        .child(
                            h_flex()
                                .flex_shrink_0()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .id("set:conn:vg-open")
                                        .h(px(24.))
                                        .px(px(8.))
                                        .rounded(px(crate::palette::RADIUS_CONTROL))
                                        .bg(if open_hover > 0.01 {
                                            p.hover
                                        } else {
                                            transparent()
                                        })
                                        .flex()
                                        .items_center()
                                        .cursor_pointer()
                                        .text_size(px(11.))
                                        .text_color(p.text_tertiary)
                                        .child("打开文件夹")
                                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                            this.set_hover_target(
                                                "set:conn:vg-open",
                                                if *h { 1. } else { 0. },
                                            );
                                            cx.notify();
                                        }))
                                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                            // 网页演示没有本机引擎目录。
                                            #[cfg(not(target_family = "wasm"))]
                                            {
                                                let dir = crate::video_extras::engines_dir();
                                                let _ = std::fs::create_dir_all(&dir);
                                                this.bg.send(crate::bg::Job::OpenPath(dir));
                                            }
                                            #[cfg(target_family = "wasm")]
                                            let _ = this;
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    div()
                                        .id("set:conn:vg-recheck")
                                        .h(px(24.))
                                        .px(px(8.))
                                        .rounded(px(crate::palette::RADIUS_CONTROL))
                                        .bg(if detect_hover > 0.01 {
                                            p.hover
                                        } else {
                                            transparent()
                                        })
                                        .flex()
                                        .items_center()
                                        .cursor_pointer()
                                        .text_size(px(11.))
                                        .text_color(p.text_tertiary)
                                        .child("重新检测")
                                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                            this.set_hover_target(
                                                "set:conn:vg-recheck",
                                                if *h { 1. } else { 0. },
                                            );
                                            cx.notify();
                                        }))
                                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                            this.request_video_engines_status();
                                            cx.notify();
                                        })),
                                ),
                        ),
                );
            }
        }
        card
    }
}
