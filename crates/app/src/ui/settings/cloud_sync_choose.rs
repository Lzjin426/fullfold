//! 设置 → 云同步：按只读检查结果确认同步图库。

use crate::state::cloud_sync::{CloudSyncErrorCategory, cloud_library_choice_availability};
use fullfold_core::CloudSyncDirectoryState;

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
        let inspection = self.cloud_sync.inspection.clone();
        let inspect_pending = self.cloud_sync.inspect_pending;
        let selected_library = self.cloud_sync.selected_library.clone();
        let generated_location = self.cloud_sync.generated_create_location.clone();
        let picker_flow = self.cloud_sync.libraries.is_some() && !self.cloud_sync.manual_location;
        let directory = inspection.as_ref().map(|value| value.directory);
        let available = directory.map(cloud_library_choice_availability);
        let target = self.cloud_sync.inspected_target.as_ref();
        let inspected = target.is_some();
        let can_join = inspected
            && available.is_some_and(|value| value.join)
            && inspection
                .as_ref()
                .and_then(|value| value.library_id.as_deref())
                .is_some_and(|id| !id.trim().is_empty());
        let can_create = inspected && available.is_some_and(|value| value.create);
        let pending = self.cloud_sync.run.pending;
        let confirm_create = can_create && self.cloud_sync.confirm_create;
        let (lib_name, _) = self.cloud_local_names();
        let local_active = self
            .cloud_sync
            .local_summary
            .as_ref()
            .map_or(0, |summary| summary.active_items);

        if inspect_pending {
            let mut lines = vec![cloud_strong(s, ct("正在只读确认云端位置…"))];
            if let Some(entry) = &selected_library {
                lines.push(cloud_note(
                    s,
                    ctf("已选择云端图库「{}」。", &[("0", entry.name.clone())]),
                ));
                lines.push(cloud_note(
                    s,
                    cloud_library_location_text(
                        target.map(|value| value.provider).unwrap_or(self.cloud_sync.provider),
                        target.map(|value| value.bucket.as_str()).unwrap_or(""),
                        &entry.location,
                    ),
                ));
            } else if let Some(location) = &generated_location {
                lines.push(cloud_note(
                    s,
                    cloud_library_location_text(
                        target.map(|value| value.provider).unwrap_or(self.cloud_sync.provider),
                        target.map(|value| value.bucket.as_str()).unwrap_or(""),
                        location,
                    ),
                ));
            }
            lines.push(cloud_note(
                s,
                ct("只读检查云端库头与位置；不会写入或创建任何内容。"),
            ));
            let back_id = "set:conn:cloud:choose-back";
            let back_label = if picker_flow {
                ct("取消并返回")
            } else {
                ct("返回修改连接")
            };
            return cloud_page_stack()
                .child(cloud_stepper(&self.palette, s, 3))
                .child(cloud_heading(s, ct("确认同步图库")))
                .child(self.cloud_local_library_block(s))
                .child(self.cloud_info_surface(s, lines))
                .child(
                    h_flex().w_full().justify_end().child(
                        self.cloud_hover_button(
                            s,
                            back_id,
                            SettingsButtonKind::Secondary,
                            back_label,
                            true,
                            cx,
                        )
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.cloud_sync_choose_back(window, cx);
                        })),
                    ),
                );
        }

        let cloud_result = match directory {
            Some(CloudSyncDirectoryState::LibraryExists) if can_join => {
                let inspection = inspection
                    .as_ref()
                    .expect("directory comes from inspection");
                let title = inspection.active_items.map_or_else(
                    || ct("找到了云端图库"),
                    |count| ctf("找到了云端图库 · {} 条", &[("0", count.to_string())]),
                );
                let mut lines = vec![cloud_strong(s, title)];
                if let Some(count) = inspection.trashed_items.filter(|count| *count > 0) {
                    lines.push(cloud_note(
                        s,
                        ctf("云端回收站另有 {} 条。", &[("0", count.to_string())]),
                    ));
                }
                lines
            }
            Some(CloudSyncDirectoryState::Missing | CloudSyncDirectoryState::Empty)
                if can_create =>
            {
                vec![
                    cloud_strong(s, ct("未找到云端图库")),
                    cloud_note(
                        s,
                        ct(
                            "如果已在另一台电脑创建过，请先返回核对服务地址、账号和同步目录或对象前缀。首次使用可在当前位置新建。",
                        ),
                    ),
                ]
            }
            Some(CloudSyncDirectoryState::Occupied) => vec![
                cloud_strong(s, ct("云端位置已被占用")),
                cloud_note(
                    s,
                    ct("这里已有其他文件或内容。请返回修改同步目录或对象前缀。"),
                ),
            ],
            _ => vec![
                cloud_strong(s, ct("无法确认云端图库")),
                cloud_note(s, ct("请返回检查连接信息。")),
            ],
        };

        let mut result_lines = cloud_result;
        if let Some(entry) = &selected_library {
            result_lines.insert(
                0,
                cloud_strong(
                    s,
                    ctf("已选择云端图库「{}」", &[("0", entry.name.clone())]),
                ),
            );
        }
        let mut root = cloud_page_stack()
            .child(cloud_stepper(&self.palette, s, 3))
            .child(cloud_heading(s, ct("确认同步图库")))
            .child(self.cloud_local_library_block(s))
            .child(self.cloud_info_surface(s, result_lines))
            .children(target.map(|target| {
                cloud_remote_location_line(s, target.provider, &target.bucket, &target.prefix)
            }));

        let back = self
            .cloud_hover_button(
                s,
                "set:conn:cloud:choose-back",
                if can_join || can_create {
                    SettingsButtonKind::Secondary
                } else {
                    SettingsButtonKind::Primary
                },
                if picker_flow {
                    ct("返回重新选择")
                } else {
                    ct("返回修改连接")
                },
                !pending,
                cx,
            )
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                if !this.cloud_sync.run.pending {
                    this.cloud_sync_choose_back(window, cx);
                }
            }));
        let mut actions = h_flex()
            .w_full()
            .flex_wrap()
            .justify_end()
            .gap(px(8.))
            .child(back);
        if can_join {
            actions = actions.child(
                self.cloud_hover_button(
                    s,
                    "set:conn:cloud:choose-join",
                    SettingsButtonKind::Primary,
                    ct("加入已有云端图库"),
                    !pending,
                    cx,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    if !this.cloud_sync.run.pending {
                        this.cloud_sync_choose_join(cx);
                    }
                })),
            );
        } else if can_create && !confirm_create {
            actions = actions.child(
                self.cloud_hover_button(
                    s,
                    "set:conn:cloud:choose-create",
                    SettingsButtonKind::Primary,
                    ct("新建云端图库"),
                    !pending,
                    cx,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.cloud_sync_choose_create_begin(cx);
                })),
            );
        }
        root = root.child(actions);

        if pending {
            let run = &self.cloud_sync.run;
            root = root.child(cloud_progress_block(
                s,
                self.palette.accent,
                run.progress.as_ref(),
                cloud_action_label(run.action.unwrap_or(fullfold_core::CloudSyncAction::Create)),
            ));
        } else if let Some(error) = self
            .cloud_sync
            .run
            .error
            .as_ref()
            .or(self.cloud_sync.inspect_error.as_ref())
        {
            root = root.child(cloud_danger(s, error.clone()));
        }
        if confirm_create {
            let interrupted = self
                .cloud_sync
                .profile
                .as_ref()
                .and_then(|profile| profile.last_error)
                == Some(CloudSyncErrorCategory::CreateInterrupted);
            let body = if interrupted {
                ct(
                    "网络中断，云端可能留有空目录。重试会复用空目录，不重复创建、不覆盖，也不会自动删除。",
                )
            } else if local_active > 0 {
                ctf(
                    "将以「{}」创建独立的云端图库。首次同步将上传本机 {} 条内容，视频原件留在本机。",
                    &[("0", lib_name), ("1", local_active.to_string())],
                )
            } else {
                ctf(
                    "将以「{}」创建独立的云端图库。这台电脑目前为空库，之后新增的内容可以同步。",
                    &[("0", lib_name)],
                )
            };
            root = root.child(
                cloud_confirm_card(s)
                    .child(cloud_strong(
                        s,
                        if interrupted {
                            ct("创建中断，重新创建？")
                        } else {
                            ct("新建云端图库？")
                        },
                    ))
                    .child(cloud_note(s, body))
                    .child(
                        h_flex()
                            .w_full()
                            .flex_wrap()
                            .justify_end()
                            .gap(px(8.))
                            .child(
                                self.cloud_hover_button(
                                    s,
                                    "set:conn:cloud:create-cancel",
                                    SettingsButtonKind::Secondary,
                                    ct("取消"),
                                    !pending,
                                    cx,
                                )
                                .on_click(cx.listener(
                                    |this, _: &ClickEvent, _, cx| {
                                        this.cloud_sync_cancel_create_confirm(cx);
                                    },
                                )),
                            )
                            .child(
                                self.cloud_hover_button(
                                    s,
                                    "set:conn:cloud:create-confirm",
                                    SettingsButtonKind::Primary,
                                    if interrupted {
                                        ct("重新创建")
                                    } else {
                                        ct("确认新建")
                                    },
                                    !pending,
                                    cx,
                                )
                                .on_click(cx.listener(
                                    |this, _: &ClickEvent, _, cx| {
                                        this.cloud_sync_confirm_create_run(cx);
                                    },
                                )),
                            ),
                    ),
            );
        }

        if let Some(target) = target {
            root = root.child(self.cloud_connection_summary(
                s,
                CloudConnectionSummary::from_target(target),
                CloudConnectionStatus::Tested,
                can_join || can_create,
                cx,
            ));
        }
        root
    }
}
