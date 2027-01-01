//! 云同步连接表单的服务商提示（坚果云 / Cloudflare R2 官方入口与取数步骤）。

use fullfold_core::CloudSyncProvider;

use super::cloud_sync::*;
use super::*;
use crate::bg::Job;

/// 坚果云应用密码官方说明（与官方固定地址预填入口同处表单附近）。
pub(crate) const JIANGGUOYUN_HELP_URL: &str = "https://help.jianguoyun.com/?p=2064";
/// Cloudflare R2 S3 API 令牌官方说明。
pub(crate) const R2_S3_HELP_URL: &str = "https://developers.cloudflare.com/r2/get-started/s3/";

impl AppView {
    pub(super) fn cloud_provider_help_block(
        &mut self,
        s: &SettingsStyle,
        provider: CloudSyncProvider,
        cx: &mut Context<Self>,
    ) -> Div {
        let (note, link_label, link_url) = match provider {
            CloudSyncProvider::WebDav => (
                ct(
                    "用坚果云？账号填登录邮箱；应用密码在网页端「账号与安全选项 → 第三方应用管理 → 添加应用密码」生成。",
                ),
                ct("查看坚果云应用密码说明"),
                JIANGGUOYUN_HELP_URL,
            ),
            CloudSyncProvider::S3 => (
                ct(
                    "用 Cloudflare R2？按 Dashboard → R2 → 存储桶 → S3 API 地址 复制实际端点；再到「管理 API 令牌 → Object Read & Write」新建令牌，复制 Access Key ID 与 Secret Access Key。区域保持 auto。通用 S3 的区域按服务商提供填写；不需要 Session Token 或额外的 Fullfold ID。",
                ),
                ct("查看 R2 S3 接入说明"),
                R2_S3_HELP_URL,
            ),
        };
        let link = div()
            .id("set:conn:cloud:provider-help-link")
            .cursor_pointer()
            .text_size(px(11.5))
            .line_height(relative(1.4))
            .text_color(self.palette.accent)
            .hover(|d| d.underline())
            .child(link_label)
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                cx.stop_propagation();
                this.bg.send(Job::OpenUrl(link_url.to_string()));
                cx.notify();
            }));
        self.cloud_info_surface(s, vec![cloud_note(s, note), div().child(link)])
    }
}
