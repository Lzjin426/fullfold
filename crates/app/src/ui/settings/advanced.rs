//! 设置 → 高级：网络代理、视频组件与隐私（统计开关）。

use super::rows::*;
use super::*;

impl AppView {
    /// 设置 → 高级：「网络代理」「视频组件」「隐私」三段。
    pub(super) fn render_settings_advanced(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let s = SettingsStyle::dialog(p.is_dark);
        let telemetry_on = self.settings.telemetry_enabled;
        let telemetry_info = app_row_info_icon(
            &s,
            IconName::Shield,
            crate::i18n::t("匿名使用统计"),
            [crate::i18n::t("仅统计启动和功能使用次数，不包含剪藏内容、网址或文件路径；关闭立即清除本地随机编号").to_string()],
        );
        let privacy = section(
            crate::i18n::t("隐私"),
            &s,
            vec![
                div().child(
                    setting_row_clickable_custom(
                        &s,
                        "set:adv:telemetry",
                        telemetry_info,
                        ink_switch(&s, telemetry_on),
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        let next = !this.settings.telemetry_enabled;
                        this.settings.telemetry_enabled = next;
                        crate::telemetry::set_enabled(next);
                        this.save_preferences();
                        cx.notify();
                    })),
                ),
            ],
        );
        v_flex()
            .gap(px(SECTION_GAP))
            .child(self.render_proxy_section(window, cx))
            .child(self.render_video_section(cx))
            .child(privacy)
    }
}
