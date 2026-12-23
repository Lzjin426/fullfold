//! 设置 → 浏览器插件：手动安装说明与离线包入口。
//!
//! 直接展示解压离线 zip、在扩展管理页开启开发者模式并加载的步骤，附离线包下载、
//! 扩展管理页地址复制与重看教程。正式安装包不再内置扩展目录，因此这里不再提供
//! 「打开文件夹」死按钮。

use super::rows::*;
use super::*;
use gpui_kit::prelude::FluentBuilder;

impl AppView {
    pub(super) fn extension_link_button(
        &mut self,
        s: &SettingsStyle,
        id: &'static str,
        label: &'static str,
        url: &'static str,
        icon: IconName,
        kind: SettingsButtonKind,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let hover = self.hover_value(id);
        let fg = match kind {
            SettingsButtonKind::Primary => s.ink_fg,
            _ => crate::palette::mix(s.text2, s.text_strong, hover),
        };
        button_shell(s, id, kind, hover, true)
            .gap(px(5.))
            .child(icon_el(icon, 12., fg))
            .child(label)
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                this.set_hover_target(id, if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.bg
                    .send(crate::bg::Job::OpenUrl(url.to_string()));
                cx.notify();
            }))
    }

    fn extension_copy_page_button(
        &mut self,
        s: &SettingsStyle,
        id: &'static str,
        page: &'static str,
        notice: &'static str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let hover = self.hover_value(id);
        let fg = crate::palette::mix(s.text2, s.text_strong, hover);
        button_shell(s, id, SettingsButtonKind::Secondary, hover, true)
            .gap(px(5.))
            .child(icon_el(IconName::Copy, 11.5, fg))
            .child(page)
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                this.set_hover_target(id, if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(page.to_string()));
                this.show_notice(notice.into());
                cx.notify();
            }))
    }

    /// 手动安装说明（不含清除按钮，由调用方追加到同组）。
    pub(super) fn render_extension_install_rows(
        &mut self,
        s: &SettingsStyle,
        cx: &mut Context<Self>,
    ) -> Vec<Div> {
        vec![self.render_manual_install_body(s, cx)]
    }

    fn render_manual_install_body(
        &mut self,
        s: &SettingsStyle,
        cx: &mut Context<Self>,
    ) -> Div {
        let download = self.extension_link_button(
            s,
            "set:ext:download-zip",
            crate::i18n::t("下载最新离线压缩包"),
            crate::extension_version::OFFLINE_EXTENSION_ZIP_URL,
            IconName::Download,
            SettingsButtonKind::Secondary,
            cx,
        );
        let copy_chrome = self.extension_copy_page_button(
            s,
            "set:ext:copy-chrome",
            "chrome://extensions",
            crate::i18n::t("已复制 chrome://extensions"),
            cx,
        );
        let copy_edge = self.extension_copy_page_button(
            s,
            "set:ext:copy-edge",
            "edge://extensions",
            crate::i18n::t("已复制 edge://extensions"),
            cx,
        );
        let replay_hover = self.hover_value("set:ext:replay-guide");
        let replay_fg = crate::palette::mix(s.text2, s.text_strong, replay_hover);
        let replay = button_shell(
            s,
            "set:ext:replay-guide",
            SettingsButtonKind::Secondary,
            replay_hover,
            true,
        )
        .gap(px(5.))
        .child(icon_el(IconName::BookOpen, 12., replay_fg))
        .child(crate::i18n::t("重看教程"))
        .on_hover(cx.listener(|this, h: &bool, _, cx| {
            this.set_hover_target("set:ext:replay-guide", if *h { 1. } else { 0. });
            cx.notify();
        }))
        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
            this.open_extension_guide(true);
            this.grid_focus.focus(window, cx);
            cx.notify();
        }));

        let intro = div()
            .text_size(px(11.5))
            .line_height(relative(1.45))
            .text_color(s.text3)
            .child(crate::i18n::t(
                "按下方步骤手动加载已解压扩展，不会自动修改浏览器。",
            ));
        let steps = v_flex()
            .gap(px(3.))
            .text_size(px(11.5))
            .line_height(relative(1.5))
            .text_color(s.text2)
            .child(crate::i18n::t(
                "1. 点上方「下载最新离线压缩包」并解压（无需 Node.js）",
            ))
            .child(crate::i18n::t(
                "2. 打开 Chrome / Edge 扩展管理页，开启「开发者模式」并点「加载已解压的扩展程序」",
            ))
            .child(crate::i18n::t(
                "3. 选择解压后的 Fullfold 扩展文件夹；点工具栏图标后按提示连接，或填入上方 6 位配对码",
            ));

        v_flex()
            .px(px(12.))
            .py(px(10.))
            .gap(px(8.))
            .child(intro)
            .child(steps)
            .child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .gap(px(6.))
                    .child(download)
                    .child(copy_chrome)
                    .child(copy_edge)
                    .child(replay),
            )
    }
}
