//! 云同步连接表单（S3 / WebDAV / 自部署密钥 / 配对码）与一键部署向导。

use super::*;
use super::widgets::*;
use gpui_kit::component::input::InputState;

fn secret_key(scene: CloudSyncScene) -> &'static str {
    match scene {
        CloudSyncScene::S3Form => "set:cloud:s3:secret-show",
        CloudSyncScene::WebDavForm => "set:cloud:dav:secret-show",
        CloudSyncScene::SelfHostedKeyForm => "set:cloud:key:secret-show",
        CloudSyncScene::SelfHostedPairForm => "set:cloud:pair:secret-show",
        CloudSyncScene::DeployWizard => "set:cloud:deploy:secret-show",
        _ => "set:cloud:secret-show",
    }
}

impl AppView {
    fn cloud_secret_toggle(
        &mut self,
        s: &SettingsStyle,
        key: &'static str,
        visible: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let hover = self.hover_value(key);
        ghost_button(s, key, if visible { "隐藏" } else { "显示" }, hover)
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                this.set_hover_target(key, if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.cloud_sync_toggle_secret(cx);
            }))
    }

    fn cloud_field_input_row(
        &mut self,
        s: &SettingsStyle,
        scene: CloudSyncScene,
        index: usize,
        inputs: &[Entity<InputState>],
        secret_visible: bool,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let spec = crate::state::cloud_sync::field_specs(scene).get(index)?;
        let input = inputs.get(index)?.clone();
        let trailing = if spec.secret {
            Some(self.cloud_secret_toggle(s, secret_key(scene), secret_visible, cx).into_any_element())
        } else {
            None
        };
        Some(cloud_field_row(s, spec.label, input, trailing))
    }

    fn cloud_group_section(
        &mut self,
        s: &SettingsStyle,
        label: &str,
        scene: CloudSyncScene,
        range: std::ops::Range<usize>,
        inputs: &[Entity<InputState>],
        secret_visible: bool,
        help_rows: Vec<Div>,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut rows: Vec<Div> = range
            .filter_map(|index| {
                self.cloud_field_input_row(s, scene, index, inputs, secret_visible, cx)
            })
            .collect();
        rows.extend(help_rows);
        section(label, s, rows)
    }

    /// 表单分组内帮助行：S3 访问凭据提示 / WebDAV 坚果云应用密码外链。
    fn cloud_form_help_rows(
        &mut self,
        s: &SettingsStyle,
        scene: CloudSyncScene,
        cx: &mut Context<Self>,
    ) -> Vec<Div> {
        match scene {
            CloudSyncScene::S3Form => vec![cloud_help_row(s, Some(S3_CREDENTIALS_HINT), None)],
            CloudSyncScene::WebDavForm => {
                let key = "set:cloud:dav:password-help";
                let hover = self.hover_value(key);
                let link = cloud_help_link_button(s, key, JIANGUOYUN_PASSWORD_HELP, hover, cx);
                vec![cloud_help_row(s, None, Some(link.into_any_element()))]
            }
            _ => Vec::new(),
        }
    }

    /// 连接表单（S3 / WebDAV / 自部署密钥 / 配对码）。
    pub(super) fn render_cloud_form(
        &mut self,
        window: &mut Window,
        s: &SettingsStyle,
        cx: &mut Context<Self>,
    ) -> Div {
        let scene = self.window_controls.cloud_sync_ui.scene;
        self.window_controls.cloud_sync_ui.ensure_draft(scene);
        let inputs = self.cloud_sync_inputs(window, cx);
        let (secret_visible, feedback, can_test, can_save, is_testing, complete, pending) = {
            let ui = &self.window_controls.cloud_sync_ui;
            let draft = ui.draft(scene);
            let pending = ui.pending_save.is_some();
            match draft {
                Some(draft) => (
                    draft.secret_visible(),
                    draft.feedback(),
                    draft.can_test() && !pending,
                    draft.can_save() && !pending,
                    draft.is_testing(),
                    draft.complete(),
                    pending,
                ),
                None => (false, None, false, false, false, false, pending),
            }
        };
        let specs = crate::state::cloud_sync::field_specs(scene);
        let split = crate::state::cloud_sync::field_split(scene);
        let help_rows = self.cloud_form_help_rows(s, scene, cx);
        let groups = if split > 0 && split < specs.len() {
            v_flex()
                .gap(px(15.))
                .pb(px(15.))
                .child(self.cloud_group_section(
                    s,
                    "存储位置",
                    scene,
                    0..split,
                    &inputs,
                    secret_visible,
                    Vec::new(),
                    cx,
                ))
                .child(self.cloud_group_section(
                    s,
                    "访问凭据",
                    scene,
                    split..specs.len(),
                    &inputs,
                    secret_visible,
                    help_rows,
                    cx,
                ))
        } else {
            v_flex().pb(px(15.)).child(self.cloud_group_section(
                s,
                "连接信息",
                scene,
                0..specs.len(),
                &inputs,
                secret_visible,
                help_rows,
                cx,
            ))
        };

        let back_key = "set:cloud:form:back";
        let back = cloud_button(
            s,
            back_key,
            "返回",
            SettingsButtonKind::Secondary,
            true,
            self.hover_value(back_key),
            |this, _, _, cx| this.cloud_sync_go_back(cx),
            cx,
        );

        let mut buttons: Vec<AnyElement> = vec![back.into_any_element()];
        let is_pair = scene == CloudSyncScene::SelfHostedPairForm;
        if !is_pair {
            let test_key = "set:cloud:form:test";
            let test_label = if is_testing { "正在测试…" } else { "测试连接" };
            let test = cloud_button(
                s,
                test_key,
                test_label,
                SettingsButtonKind::Secondary,
                can_test,
                self.hover_value(test_key),
                move |this, _, _, cx| this.cloud_sync_form_test(scene, cx),
                cx,
            );
            buttons.push(test.into_any_element());
        }
        let save_key = "set:cloud:form:save";
        let (save_label, save_enabled, save_pair) = if is_pair {
            ("配对并同步", complete && !is_testing && !pending, true)
        } else {
            ("保存并开始同步", can_save && !is_testing && !pending, false)
        };
        let primary = if save_pair {
            cloud_button(
                s,
                save_key,
                save_label,
                SettingsButtonKind::Primary,
                save_enabled,
                self.hover_value(save_key),
                move |this, _, _, cx| this.cloud_sync_pair_submit(scene, cx),
                cx,
            )
        } else {
            cloud_button(
                s,
                save_key,
                save_label,
                SettingsButtonKind::Primary,
                save_enabled,
                self.hover_value(save_key),
                move |this, _, _, cx| this.cloud_sync_form_save(scene, cx),
                cx,
            )
        };
        buttons.push(primary.into_any_element());

        let notes = crate::state::cloud_sync::form_notes(scene);
        v_flex()
            .child(cloud_intro(s, crate::state::cloud_sync::form_intro(scene)))
            .child(groups)
            .child(div().mt(px(2.)).child(cloud_note_lines(s, notes)))
            .child(cloud_feedback_row(s, feedback))
            .child(cloud_actionbar(s, buttons))
    }

    /// 一键部署向导（scene DeployWizard）。
    ///
    /// 操作组（返回 + 开始/继续部署）紧邻令牌输入框下方 8px 并靠右；错误在其下置换行，
    /// 均排在帮助与进度之前；不展示「已用 N 秒」，保留进度条与当前步骤。
    pub(super) fn render_cloud_deploy_wizard(
        &mut self,
        window: &mut Window,
        s: &SettingsStyle,
        cx: &mut Context<Self>,
    ) -> Div {
        let scene = CloudSyncScene::DeployWizard;
        self.window_controls.cloud_sync_ui.ensure_draft(scene);
        let inputs = self.cloud_sync_inputs(window, cx);
        let (secret_visible, complete, deploy) = {
            let ui = &self.window_controls.cloud_sync_ui;
            let visible = ui
                .draft(scene)
                .is_some_and(|draft| draft.secret_visible());
            let complete = ui.draft(scene).is_some_and(|draft| draft.complete());
            (visible, complete, ui.deploy.clone())
        };

        let token_row = self
            .cloud_field_input_row(s, scene, 0, &inputs, secret_visible, cx)
            .into_iter()
            .collect::<Vec<_>>();
        let auth_section = section("授权 Cloudflare", s, token_row);

        let back_key = "set:cloud:deploy:back";
        let back = cloud_button(
            s,
            back_key,
            "返回",
            SettingsButtonKind::Secondary,
            true,
            self.hover_value(back_key),
            |this, _, _, cx| this.cloud_sync_go_back(cx),
            cx,
        );
        let start_key = "set:cloud:deploy:start";
        let start_enabled = deploy.can_start(complete) && !deploy.is_running();
        let start = cloud_button(
            s,
            start_key,
            deploy.primary_label(),
            SettingsButtonKind::Primary,
            start_enabled,
            self.hover_value(start_key),
            |this, _, _, cx| this.cloud_sync_deploy_start_or_resume(cx),
            cx,
        );
        // 操作组：令牌行下 8px、靠右、主按钮在右；不放底部避免重复。
        let action_row = h_flex()
            .w_full()
            .items_center()
            .justify_end()
            .gap(px(8.))
            .mt(px(8.))
            .child(back)
            .child(start);

        let feedback = deploy.failure().map(|message| FormFeedback {
            text: message.to_string(),
            kind: FormFeedbackKind::Fail,
        });
        let error_row = feedback.map(|feedback| {
            div()
                .w_full()
                .min_w(px(0.))
                .child(cloud_feedback_row(s, Some(feedback)))
        });

        let help_key = "set:cloud:deploy:token-help";
        let help_hover = self.hover_value(help_key);
        let help_row = cloud_help_row(
            s,
            Some(CLOUDFLARE_TOKEN_HINT),
            Some(
                cloud_help_link_button(s, help_key, CLOUDFLARE_TOKENS_HELP, help_hover, cx)
                    .into_any_element(),
            ),
        );
        let help_card = group_surface(s).child(help_row);

        let progress_header = h_flex()
            .w_full()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(s.text)
                    .child("部署进度"),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(s.text2)
                    .child(format!("步骤 {}/3", deploy.stage() + 1)),
            );

        let bar = h_flex()
            .w_full()
            .h(px(6.))
            .mt(px(10.))
            .mb(px(14.))
            .rounded(px(6.))
            .overflow_hidden()
            .bg(s.group_bg)
            .child(
                div()
                    .h_full()
                    .w(relative(deploy.fraction()))
                    .rounded(px(6.))
                    .bg(s.ink),
            );

        let mut steps = group_surface(s).px(px(12.));
        for (index, label) in crate::state::cloud_sync::DEPLOY_STEPS.iter().enumerate() {
            if index > 0 {
                steps = steps.child(div().h(px(1.)).w_full().bg(s.divider));
            }
            let current = deploy.step_current(index);
            let done = deploy.step_done(index);
            let num_bg = if current { s.ink } else { s.control_bg };
            let num_fg = if current { s.ink_fg } else { s.text2 };
            let num = div()
                .flex_shrink_0()
                .w(px(26.))
                .h(px(26.))
                .rounded(px(13.))
                .bg(num_bg)
                .flex()
                .items_center()
                .justify_center()
                .when(done, |d| d.child(icon_el(IconName::CircleCheck, 15., s.text2)))
                .when(!done, |d| {
                    d.text_size(px(12.))
                        .text_color(num_fg)
                        .child((index + 1).to_string())
                });
            let label_color = if current { s.text } else { s.text2 };
            steps = steps.child(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap(px(13.))
                    .px(px(4.))
                    .py(px(12.))
                    .child(num)
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(13.))
                            .text_color(label_color)
                            .child((*label).to_string()),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(12.))
                            .text_color(s.text2)
                            .child(deploy.step_label(index)),
                    ),
            );
        }

        let notes = crate::state::cloud_sync::form_notes(scene);
        let running_note = deploy
            .is_running()
            .then(|| deploy.running_note().to_string());
        v_flex()
            .child(cloud_intro(s, crate::state::cloud_sync::form_intro(scene)))
            .child(auth_section)
            .child(action_row)
            .when(error_row.is_some(), |d| {
                d.child(error_row.unwrap_or_else(|| div()))
            })
            .child(div().mt(px(10.)).child(help_card))
            .child(progress_header)
            .child(bar)
            .when(running_note.is_some(), |d| {
                d.child(
                    div()
                        .mb(px(10.))
                        .mx(px(3.))
                        .text_size(px(12.))
                        .text_color(s.text2)
                        .child(running_note.unwrap_or_default()),
                )
            })
            .child(steps)
            .child(div().mt(px(13.)).mx(px(3.)).child(cloud_note_lines(s, notes)))
    }
}
