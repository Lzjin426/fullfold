//! 设置 → 云同步：选择云端图库（加入已有 / 这台电脑新建）。

use fullfold_core::{CloudSyncDirectoryState, CloudSyncProvider};
use crate::state::cloud_sync::{
    CloudSyncErrorCategory, cloud_library_choice_availability, directory_allows_create,
    directory_allows_join,
};

use super::cloud_sync::*;
use super::cloud_sync_summary::{CloudConnectionStatus, CloudConnectionSummary};
use super::rows::*;
use super::*;

impl AppView {
    pub(super) fn render_cloud_choose_library(
        &mut self,
        s: &SettingsStyle,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let inspection = self.cloud_sync.inspection.clone();
        let summary = self.cloud_sync.local_summary.clone().unwrap_or_default();
        let run_pending = self.cloud_sync.run.pending;
        let inspect_error = self.cloud_sync.inspect_error.clone();
        let run_error = self.cloud_sync.run.error.clone();
        let confirm_create = self.cloud_sync.confirm_create;
        let progress = self.cloud_sync.run.progress.clone();
        let action = self.cloud_sync.run.action;
        let (lib_name, _) = self.cloud_local_names();
        let header = h_flex()
            .w_full()
            .items_center()
            .gap(px(11.))
            .child(cloud_icon_tile(
                &p,
                s,
                match self.cloud_sync.provider {
                    CloudSyncProvider::WebDav => IconName::Cloud,
                    CloudSyncProvider::S3 => IconName::Grid2x2,
                },
                38.,
            ))
            .child(cloud_heading(s, ct("选择云端图库")));
        let connection = self.cloud_sync.inspected_target.as_ref().map(|target| {
            self.cloud_connection_summary(
                s, CloudConnectionSummary::from_target(target), CloudConnectionStatus::Tested, cx,
            )
        });

        let directory = inspection
            .as_ref()
            .map(|value| value.directory)
            .unwrap_or(CloudSyncDirectoryState::Missing);
        let cloud_active = inspection
            .as_ref()
            .and_then(|value| value.active_items)
            .unwrap_or(0);
        let cloud_trashed = inspection
            .as_ref()
            .and_then(|value| value.trashed_items)
            .unwrap_or(0);
        let notice_lines: Vec<Div> = match directory {
            CloudSyncDirectoryState::LibraryExists => {
                let mut lines = vec![cloud_strong(
                    s,
                    ctf(
                        "找到了云端图库 · {} 条",
                        &[("0", format!("{cloud_active}"))],
                    ),
                )];
                lines.push(cloud_note(
                    s,
                    if cloud_active == 0 {
                        ct("此目录已有云端图库（当前 0 条），也是既有云库，不能覆盖新建；可加入已有云端图库（可合并或单独下载）。要新建请返回上一步更换同步目录/前缀。")
                    } else {
                        ct("此目录已有云端图库，不能覆盖新建；可加入已有云端图库（可合并或单独下载），原图库保留。要新建请返回上一步更换同步目录/前缀。")
                    },
                ));
                if cloud_trashed > 0 {
                    lines.push(cloud_note(
                        s,
                        ctf(
                            "云端回收站另有 {} 条；加入后可合并或单独下载，原图库保留。",
                            &[("0", format!("{cloud_trashed}"))],
                        ),
                    ));
                } else {
                    lines.push(cloud_note(
                        s,
                        ct("第二台电脑可以直接加入，也可以合并或单独下载，原图库保留。"),
                    ));
                }
                lines
            }
            CloudSyncDirectoryState::Missing => vec![
                cloud_note(
                    s,
                    ct("当前目录或对象前缀不存在。第一次使用，可以从这台电脑新建云端图库。"),
                ),
                cloud_note(
                    s,
                    ct("已在其他电脑创建过？请返回核对账号与同步目录。"),
                ),
            ],
            CloudSyncDirectoryState::Empty => vec![cloud_note(
                s,
                ct("当前目录或对象前缀为空。第一次使用，可以从这台电脑新建云端图库。"),
            )],
            CloudSyncDirectoryState::Occupied => vec![cloud_danger(
                s,
                ct("当前目录或对象前缀被其他文件或内容占用，请返回修改同步目录/前缀；不会覆盖已有内容。"),
            )],
        };
        let notice = self.cloud_info_surface(s, notice_lines);

        let local_nonempty =
            summary.active_items + summary.trashed_items > 0 || summary.has_config;
        let join_desc = match directory {
            CloudSyncDirectoryState::LibraryExists => {
                if local_nonempty {
                    ctf(
                        "本机「{}」已有 {} 条内容{}。可合并或单独下载，原图库保留。",
                        &[
                            ("0", lib_name.clone()),
                            ("1", format!("{}", summary.active_items)),
                            (
                                "2",
                                if summary.trashed_items > 0 {
                                    ctf(
                                        "（回收站另有 {} 条留在原库）",
                                        &[("0", format!("{}", summary.trashed_items))],
                                    )
                                } else {
                                    String::new()
                                },
                            ),
                        ],
                    )
                } else if summary.has_config {
                    ct("本机已有图库配置（文件夹/标签等）。可合并或单独下载，原图库保留。")
                } else {
                    ct("本机图库为空。将下载云端图库内容，之后两台电脑同步同一份图库。")
                }
            }
            _ => ct("当前目录没有可加入的云端图库；请先核对账号和同步目录，或由第一台电脑新建。"),
        };
        let create_desc = match directory {
            CloudSyncDirectoryState::LibraryExists => ct("当前目录已有云端图库（即使 0 条也是既有云库），不能覆盖新建；请返回上一步更换同步目录/前缀。"),
            CloudSyncDirectoryState::Occupied => ct("当前目录或对象前缀被其他文件占用，不能新建；请返回上一步更换同步目录/前缀。"),
            _ if summary.active_items > 0 => ctf(
                "用「{}」的 {} 条内容创建独立云端图库，不会覆盖已有图库。",
                &[
                    ("0", lib_name.clone()),
                    ("1", format!("{}", summary.active_items)),
                ],
            ),
            _ => ctf(
                "用「{}」从空图库开始创建独立云端图库，不会覆盖已有图库。",
                &[("0", lib_name.clone())],
            ),
        };
        let options_disabled = run_pending;
        let availability = cloud_library_choice_availability(directory);
        let join_enabled = availability.join && !options_disabled;
        let create_enabled = availability.create && !options_disabled;
        let join_id = "set:conn:cloud:choose-join";
        let create_id = "set:conn:cloud:choose-create";
        let join_card = self
            .cloud_option_card(
                s,
                join_id,
                IconName::Download,
                ct("加入已有云端图库"),
                join_desc,
                join_enabled,
                cx,
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                if !this.cloud_sync.run.pending
                    && this.cloud_sync.inspection.as_ref().is_some_and(|inspection| {
                        directory_allows_join(inspection.directory)
                    })
                {
                    this.cloud_sync_choose_join(cx);
                }
            }));
        let create_card = self
            .cloud_option_card(
                s,
                create_id,
                IconName::Plus,
                ct("这台电脑新建云端图库"),
                create_desc,
                create_enabled,
                cx,
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                if !this.cloud_sync.run.pending
                    && this.cloud_sync.inspection.as_ref().is_some_and(|inspection| {
                        directory_allows_create(inspection.directory)
                    })
                {
                    this.cloud_sync_choose_create_begin(cx);
                }
            }));

        let status: Option<Div> = if run_pending {
            Some(cloud_progress_block(
                s,
                p.accent,
                progress.as_ref(),
                cloud_action_label(action.unwrap_or(fullfold_core::CloudSyncAction::Create)),
            ))
        } else if let Some(error) = run_error {
            Some(cloud_danger(s, error))
        } else {
            inspect_error.map(|error| cloud_danger(s, error))
        };

        let mut root = cloud_page_stack()
            .child(cloud_stepper(&p, s, 3))
            .child(header)
            .children(connection)
            .child(self.cloud_local_library_block(s))
            .child(notice)
            .child(join_card)
            .child(create_card);
        if let Some(status) = status {
            root = root.child(status);
        }
        if confirm_create && create_enabled {
            let cancel_id = "set:conn:cloud:create-cancel";
            let confirm_id = "set:conn:cloud:create-confirm";
            let interrupted = self
                .cloud_sync
                .profile
                .as_ref()
                .and_then(|profile| profile.last_error)
                == Some(CloudSyncErrorCategory::CreateInterrupted);
            let body = if interrupted {
                ct("网络中断，云端可能留有空目录。重试会复用空目录，不重复创建、不覆盖，也不会自动删除。")
            } else if summary.active_items > 0 {
                ctf(
                    "将以「{}」创建独立的云端图库。首次同步将上传本机 {} 条内容，视频原件留在本机。",
                    &[
                        ("0", lib_name.clone()),
                        ("1", format!("{}", summary.active_items)),
                    ],
                )
            } else {
                ctf(
                    "将以「{}」创建独立的云端图库。这台电脑目前为空库，之后新增的内容可以同步。",
                    &[("0", lib_name.clone())],
                )
            };
            let confirm_label = if interrupted { ct("重新创建") } else { ct("确认新建") };
            root = root.child(
                cloud_confirm_card(s)
                    .child(cloud_strong(
                        s,
                        if interrupted { ct("创建中断，重新创建？") } else { ct("新建云端图库？") },
                    ))
                    .child(cloud_strong(
                        s,
                        ctf(
                            "本机图库：『{}』（{} 条内容）",
                            &[("0", lib_name.clone()), ("1", format!("{}", summary.active_items))],
                        ),
                    ))
                    .child(cloud_note(s, body))
                    .child(cloud_note(s, ct("已有云端图库保持不变。")))
                    .child(
                        h_flex()
                            .w_full()
                            .justify_end()
                            .gap(px(8.))
                            .child(
                                self.cloud_hover_button(
                                    s,
                                    cancel_id,
                                    SettingsButtonKind::Ghost,
                                    ct("取消"),
                                    true,
                                    cx,
                                )
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.cloud_sync_cancel_create_confirm(cx);
                                })),
                            )
                            .child(
                                self.cloud_hover_button(
                                    s,
                                    confirm_id,
                                    SettingsButtonKind::Primary,
                                    confirm_label,
                                    !run_pending,
                                    cx,
                                )
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.cloud_sync_confirm_create_run(cx);
                                })),
                            ),
                    ),
            );
        }
        let back_id = "set:conn:cloud:choose-back";
        root.child(
            h_flex().w_full().justify_end().child(
                self.cloud_hover_button(
                    s,
                    back_id,
                    SettingsButtonKind::Secondary,
                    ct("上一步"),
                    !run_pending,
                    cx,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.cloud_sync_choose_back(window, cx);
                })),
            ),
        )
    }
}
