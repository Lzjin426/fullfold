//! 云同步初始接入页：S3 / WebDAV / 一键自部署三选一 + 连接已有自部署服务器。

use super::*;
use super::widgets::*;

fn provider_card(
    s: &SettingsStyle,
    icon: IconName,
    title: &str,
    notes: &[&str],
    buttons: Vec<Stateful<Div>>,
) -> Div {
    v_flex()
        .gap(px(10.))
        .px(px(16.))
        .py(px(15.))
        .rounded(px(crate::palette::RADIUS_CARD))
        .bg(s.group_bg)
        .shadow(s.group_shadow.clone())
        .child(
            v_flex()
                .gap(px(4.))
                .child(
                    h_flex()
                        .items_center()
                        .gap(px(7.))
                        .child(icon_el(icon, 16., s.text2))
                        .child(
                            div()
                                .text_size(px(13.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(s.text_strong)
                                .child(title.to_string()),
                        ),
                )
                .child(cloud_note_lines(s, notes)),
        )
        .child(
            h_flex()
                .w_full()
                .items_center()
                .flex_wrap()
                .gap(px(8.))
                .children(buttons),
        )
}

impl AppView {
    /// 初始接入页（scene Start）。
    pub(super) fn render_cloud_start(
        &mut self,
        s: &SettingsStyle,
        cx: &mut Context<Self>,
    ) -> Div {
        let connected = self.cloud_sync.connected();
        let expanded = self.window_controls.cloud_sync_ui.start_expanded;
        let deploy_resume = self
            .window_controls
            .cloud_sync_ui
            .deploy
            .shows_resume_on_start();

        let s3_key = "set:cloud:start:s3";
        let s3_btn = cloud_button(
            s,
            s3_key,
            "连接 S3 存储",
            SettingsButtonKind::Primary,
            true,
            self.hover_value(s3_key),
            |this, _, _, cx| {
                this.cloud_sync_open_form(CloudSyncScene::S3Form, cx);
            },
            cx,
        );

        let webdav_key = "set:cloud:start:webdav";
        let webdav_btn = cloud_button(
            s,
            webdav_key,
            "连接 WebDAV",
            SettingsButtonKind::Primary,
            true,
            self.hover_value(webdav_key),
            |this, _, _, cx| {
                this.cloud_sync_open_form(CloudSyncScene::WebDavForm, cx);
            },
            cx,
        );

        let deploy_key = "set:cloud:start:deploy";
        let deploy_label = if deploy_resume {
            "继续部署"
        } else {
            "一键部署（19 秒向导）"
        };
        let deploy_btn = cloud_button(
            s,
            deploy_key,
            deploy_label,
            SettingsButtonKind::Primary,
            true,
            self.hover_value(deploy_key),
            |this, _, _, cx| {
                this.cloud_sync_open_form(CloudSyncScene::DeployWizard, cx);
            },
            cx,
        );

        let expand_key = "set:cloud:start:expand";
        let expand_hover = self.hover_value(expand_key);
        let expand_btn = ghost_button(s, expand_key, "连接已有自部署服务器", expand_hover)
            .child(icon_el(
                if expanded {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                },
                12.,
                s.text2,
            ))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("set:cloud:start:expand", if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.cloud_sync_toggle_start_expanded(cx);
            }));

        let mut deploy_buttons = vec![deploy_btn, expand_btn];
        if expanded {
            let key_form_key = "set:cloud:start:key";
            deploy_buttons.push(cloud_button(
                s,
                key_form_key,
                "用密钥连接",
                SettingsButtonKind::Secondary,
                true,
                self.hover_value(key_form_key),
                |this, _, _, cx| {
                    this.cloud_sync_open_form(CloudSyncScene::SelfHostedKeyForm, cx);
                },
                cx,
            ));
            let pair_form_key = "set:cloud:start:pair";
            deploy_buttons.push(cloud_button(
                s,
                pair_form_key,
                "使用配对码",
                SettingsButtonKind::Secondary,
                true,
                self.hover_value(pair_form_key),
                |this, _, _, cx| {
                    this.cloud_sync_open_form(CloudSyncScene::SelfHostedPairForm, cx);
                },
                cx,
            ));
        }

        v_flex()
            .child(cloud_intro(s, start_intro(connected)))
            .child(div().mb(px(6.)).child(group_label("接入自己的存储", s)))
            .child(
                v_flex()
                    .gap(px(12.))
                    .child(provider_card(
                        s,
                        IconName::HardDrive,
                        "S3 兼容对象存储",
                        &["支持 Cloudflare R2、阿里云 OSS、腾讯云 COS 和 MinIO。密钥只保存在本机钥匙串。"],
                        vec![s3_btn],
                    ))
                    .child(provider_card(
                        s,
                        IconName::Server,
                        "WebDAV",
                        &["支持坚果云、Nextcloud、群晖等。连接坚果云时，请使用应用密码。"],
                        vec![webdav_btn],
                    ))
                    .child(provider_card(
                        s,
                        IconName::Cloud,
                        "一键部署到自己的 Cloudflare",
                        &[
                            "用免费 Cloudflare 账号约 19 秒就能部署，数据由你掌握。",
                            "默认 4 GiB，无需绑卡。启用 R2 后可达 9 GiB。",
                        ],
                        deploy_buttons,
                    )),
            )
            .child(
                div().mt(px(13.)).mx(px(3.)).child(cloud_note_lines(
                    s,
                    &["同步元数据、封面、正文与快照、批注高亮和普通图片。大视频默认不上传，另一台电脑可按需下载。"],
                )),
            )
    }
}
