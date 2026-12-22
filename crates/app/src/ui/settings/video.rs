//! 设置 → 高级：视频离线组件分组。

use super::rows::*;
use super::*;

use fullfold_core::video::{EngineTool, InstalledKind};

impl AppView {
    /// 设置 → 高级：「视频离线组件」分组（检测 / 引导安装 / 本地导入 / 路径状态）。
    ///
    /// 进入页面检测一次，安装进度由后台消息就地更新；全程无轮询。
    pub(super) fn render_video_section(&mut self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let s = SettingsStyle::dialog(p.is_dark);
        let install_ui = self
            .video
            .install
            .as_ref()
            .map(|ui| (ui.tool, ui.stage, ui.downloaded, ui.total, ui.cancelling));
        let detect_hover = self.hover_value("set:conn:vg-recheck");
        let open_hover = self.hover_value("set:conn:vg-open");

        let recheck_button =
            |hover: f32| ghost_button(&s, "set:conn:vg-recheck", crate::i18n::t("重新检测"), hover);

        let mut rows: Vec<Div> = Vec::new();
        // 按需下载开关：默认关闭，只轻存封面/标题/正文/原视频链接；开启后剪藏时自动落盘。
        let auto_on = self.settings.video_auto_download_on_clip;
        rows.push(
            div().child(
                setting_row_clickable_custom(
                    &s,
                    "set:conn:vg-auto-download",
                    app_row_info_icon(
                        &s,
                        IconName::Download,
                        crate::i18n::t("剪藏时自动离线下载"),
                        [crate::i18n::t(
                            "默认关闭：剪藏视频只保存封面、标题、正文与原视频链接，需要时再手动离线下载",
                        )
                        .to_string()],
                    ),
                    ink_switch(&s, auto_on),
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.settings.video_auto_download_on_clip =
                        !this.settings.video_auto_download_on_clip;
                    this.save_preferences();
                    cx.notify();
                })),
            ),
        );

        match self.video.engines.clone() {
            None => {
                rows.push(setting_row(
                    &s,
                    crate::i18n::t("检测状态"),
                    Some(crate::i18n::t("正在检测引擎安装状态…").to_string()),
                    div(),
                ));
            }
            Some(Err(error)) => {
                let info = v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(s.text)
                            .child(crate::i18n::t("引擎检测失败")),
                    )
                    .child(
                        div()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .text_size(px(11.5))
                            .text_color(p.danger)
                            .child(crate::i18n::tf(
                                "检测失败：{error}",
                                &[("error", format!("{}", error))],
                            )),
                    );
                let btn = recheck_button(detect_hover)
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("set:conn:vg-recheck", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.request_video_engines_status();
                        cx.notify();
                    }));
                rows.push(setting_row_custom(&s, info, btn));
            }
            Some(Ok(report)) => {
                for row in &report.rows {
                    let installing = install_ui.filter(|(tool, ..)| *tool == row.tool);
                    let other_installing = install_ui.is_some() && installing.is_none();
                    let status = if let Some((_, stage, downloaded, total, cancelling)) = installing
                    {
                        if cancelling {
                            crate::i18n::t("正在取消…").to_string()
                        } else {
                            match stage {
                                "verify" => crate::i18n::t("校验文件完整性…").to_string(),
                                "extract" => crate::i18n::t("解压中…").to_string(),
                                "retry" => crate::i18n::t("网络重试中…").to_string(),
                                _ => match total.filter(|total| *total > 0) {
                                    Some(total) => crate::i18n::tf(
                                        "下载中 {} / {}",
                                        &[
                                            (
                                                "0",
                                                format!(
                                                    "{}",
                                                    crate::video_intake::bytes_label(downloaded)
                                                ),
                                            ),
                                            (
                                                "1",
                                                format!(
                                                    "{}",
                                                    crate::video_intake::bytes_label(total)
                                                ),
                                            ),
                                        ],
                                    ),
                                    None => crate::i18n::tf(
                                        "下载中 {}",
                                        &[(
                                            "0",
                                            format!(
                                                "{}",
                                                crate::video_intake::bytes_label(downloaded)
                                            ),
                                        )],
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
                            Some(InstalledKind::Imported) => crate::i18n::tf(
                                "已导入本地版本{version}",
                                &[("version", format!("{}", version))],
                            ),
                            _ => crate::i18n::tf(
                                "已安装{version}",
                                &[("version", format!("{}", version))],
                            ),
                        }
                    } else if row.system_path.is_some() {
                        crate::i18n::t("已找到本机版本，可直接使用").to_string()
                    } else {
                        let size = row
                            .bytes
                            .map(crate::video_intake::bytes_label)
                            .map(|size| {
                                crate::i18n::tf(" · 约 {size}", &[("size", format!("{}", size))])
                            })
                            .unwrap_or_default();
                        let version = row
                            .version
                            .as_deref()
                            .map(|version| format!(" · v{version}"))
                            .unwrap_or_default();
                        crate::i18n::tf(
                            "未安装{version}{size}",
                            &[
                                ("version", format!("{}", version)),
                                ("size", format!("{}", size)),
                            ],
                        )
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
                                ghost_button(
                                    &s,
                                    "set:conn:vg-cancel",
                                    crate::i18n::t("取消"),
                                    cancel_hover,
                                )
                                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                    this.set_hover_target(
                                        "set:conn:vg-cancel",
                                        if *h { 1. } else { 0. },
                                    );
                                    cx.notify();
                                }))
                                .on_click(cx.listener(
                                    |this, _: &ClickEvent, _, cx| {
                                        this.cancel_video_engine_install(cx);
                                    },
                                )),
                            );
                        }
                        if stage == "download"
                            && let Some(total) = total.filter(|total| *total > 0)
                        {
                            let percent = (downloaded.saturating_mul(100) / total).min(100);
                            action = action.child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(s.text3)
                                    .child(format!("{percent}%")),
                            );
                        }
                    } else if other_installing {
                        action = action.child(
                            div()
                                .text_size(px(11.))
                                .text_color(s.text3)
                                .child(crate::i18n::t("等待其它引擎")),
                        );
                    } else if !row.installed && row.system_path.is_none() {
                        let tool = row.tool;
                        let install_key = match tool {
                            EngineTool::YtDlp => "set:conn:vg-install-yt",
                            EngineTool::Ffmpeg => "set:conn:vg-install-ff",
                        };
                        let install_hover = self.hover_value(install_key);
                        action = action.child(
                            small_button(&s, install_key, crate::i18n::t("安装"), install_hover)
                                .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                                    this.set_hover_target(install_key, if *h { 1. } else { 0. });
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
                            ghost_button(
                                &s,
                                import_key,
                                if self.video.importing {
                                    crate::i18n::t("导入中…")
                                } else {
                                    crate::i18n::t("本地导入")
                                },
                                import_hover,
                            )
                            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                                this.set_hover_target(import_key, if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(
                                move |this, _: &ClickEvent, _, cx| {
                                    this.start_video_engine_import(tool, cx);
                                },
                            )),
                        );
                    }

                    let (title, tool_name) = match row.tool {
                        EngineTool::YtDlp => (crate::i18n::t("视频下载器"), "yt-dlp"),
                        EngineTool::Ffmpeg => (crate::i18n::t("音视频合成器"), "FFmpeg"),
                    };
                    let status = format!("{tool_name} · {status}");
                    let icon = match row.tool {
                        EngineTool::YtDlp => IconName::Wrench,
                        EngineTool::Ffmpeg => IconName::HardDrive,
                    };
                    let mut info = v_flex()
                        .flex_1()
                        .min_w(px(0.))
                        .gap(px(2.))
                        .child(app_row_info_icon(&s, icon, title, std::iter::once(status)));
                    if let Some(path) = path_text {
                        info = info.child(
                            div()
                                .pl(px(47.))
                                .overflow_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .text_size(px(11.))
                                .text_color(s.text3)
                                .child(path),
                        );
                    }
                    rows.push(setting_row_custom(&s, info, action));

                    if let Some((_, stage, downloaded, total, cancelling)) = installing
                        && stage == "download"
                        && !cancelling
                        && let Some(total) = total.filter(|total| *total > 0)
                    {
                        rows.push(
                            div().px(px(12.)).py(px(6.)).child(
                                div().w_full().h(px(2.)).rounded(px(1.)).bg(s.hover).child(
                                    div()
                                        .h(px(2.))
                                        .rounded(px(1.))
                                        .w(relative(
                                            (downloaded.min(total) as f32 / total as f32)
                                                .clamp(0.0, 1.0),
                                        ))
                                        .bg(s.ink),
                                ),
                            ),
                        );
                    }
                }

                // 失败原因持久留在分组下方（直到重试成功），带一键重试。
                if let Some(error) = self.video.install_error.clone() {
                    let retry_hover = self.hover_value("set:conn:vg-retry");
                    let retry_btn = small_button(
                        &s,
                        "set:conn:vg-retry",
                        crate::i18n::t("一键重试"),
                        retry_hover,
                    )
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("set:conn:vg-retry", if *h { 1. } else { 0. });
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
                                            .find(|row| !row.installed && row.system_path.is_none())
                                            .map(|row| row.tool)
                                    })
                                })
                            })
                            .unwrap_or(EngineTool::YtDlp);
                        this.start_video_engine_install(tool, cx);
                    }));
                    rows.push(
                        div().child(
                            v_flex()
                                .px(px(12.))
                                .py(px(8.))
                                .gap(px(6.))
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .line_height(relative(1.45))
                                        .text_color(p.danger)
                                        .child(error),
                                )
                                .child(retry_btn),
                        ),
                    );
                }

                // 底部引擎目录与维护动作（保持最后一行无底线）。
                let open_btn = ghost_button(
                    &s,
                    "set:conn:vg-open",
                    crate::i18n::t("打开文件夹"),
                    open_hover,
                )
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("set:conn:vg-open", if *h { 1. } else { 0. });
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
                }));
                let recheck_btn = recheck_button(detect_hover)
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("set:conn:vg-recheck", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.request_video_engines_status();
                        cx.notify();
                    }));
                let footer_ctl = h_flex()
                    .items_center()
                    .gap(px(4.))
                    .child(open_btn)
                    .child(recheck_btn);
                rows.push(setting_row_custom(
                    &s,
                    row_info_lines(
                        &s,
                        crate::i18n::t("本地工具"),
                        [format!(
                            "{}：{}",
                            crate::i18n::t("引擎目录"),
                            report.dir.display()
                        )],
                    ),
                    footer_ctl,
                ));
            }
        }

        section(crate::i18n::t("视频组件"), &s, rows)
    }
}
