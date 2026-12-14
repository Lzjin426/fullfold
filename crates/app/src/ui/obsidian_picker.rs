//! 「接入 Obsidian 仓库」选择器：自动列出本机已登记且存在的 Obsidian 库，
//! 并展示解析出的默认素材/附件目录；同时保留手动选择库文件夹的兜底入口。
//!
//! 只读：这里只读 `obsidian.json` 与 `.obsidian/app.json`，绝不写入库内任何文件。

use fullfold_core::config::settings::ExternalRepoKind;
use fullfold_core::external_source::ObsidianVault;
use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::AppView;
use crate::bg::Job;
use crate::palette::{RADIUS_CARD, RADIUS_CONTROL, RADIUS_DIALOG, alpha_mul};
use crate::ui::metrics;
use crate::ui::quiet_gallery_view::{quiet_repo_available, quiet_repo_id};
use crate::ui::widgets::*;

const PICKER_W: f32 = 520.0;
const ROW_H: f32 = 58.0;

/// 选择器状态：库列表来自后台自动发现，只存本弹窗生命周期内。
pub(crate) struct ObsidianPicker {
    pub loading: bool,
    pub vaults: Vec<ObsidianVault>,
}

impl AppView {
    /// `+` 菜单 →「Obsidian 仓库」：打开选择器并后台发现本机库。
    pub fn open_obsidian_picker(&mut self, cx: &mut Context<Self>) {
        self.close_popup();
        self.navigation.context_menu = None;
        self.quiet.repo_picker = None;
        self.quiet.obsidian_picker = Some(ObsidianPicker {
            loading: true,
            vaults: Vec::new(),
        });
        self.bg.send(Job::ObsidianLoadVaults);
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        cx.notify();
    }

    pub fn close_obsidian_picker(&mut self) {
        if self.quiet.obsidian_picker.take().is_some() {
            #[cfg(feature = "devtools")]
            {
                self.dev_dirty = true;
            }
        }
    }

    /// 自动发现结果落地。
    pub fn handle_obsidian_vaults(&mut self, vaults: Vec<ObsidianVault>) {
        let Some(picker) = &mut self.quiet.obsidian_picker else {
            return;
        };
        picker.loading = false;
        picker.vaults = vaults;
    }

    /// 选中一个库：挂载库根（扫描时再解析附件目录），去重后切过去。
    pub fn import_obsidian_vault(
        &mut self,
        vault: ObsidianVault,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.import_external_repo(
            ExternalRepoKind::Obsidian,
            vault.name,
            vault.root.display().to_string(),
            window,
            cx,
        );
        self.quiet.obsidian_picker = None;
    }

    /// 兜底：手动选择一个 Obsidian 库文件夹（读取其 `.obsidian/app.json` 决定扫描根）。
    pub fn pick_obsidian_vault_folder(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let Some(path) = crate::pick::folder("选择 Obsidian 库文件夹").await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                let vault = fullfold_core::external_source::vault_from_root(path);
                this.import_obsidian_vault(vault, window, cx);
            });
        })
        .detach();
    }

    /// 某个库是否已挂载（按库根路径 id 判定）。
    fn obsidian_vault_imported(&self, vault: &ObsidianVault) -> bool {
        let id = quiet_repo_id(&vault.root.display().to_string());
        self.quiet.repos.iter().any(|repo| repo.id == id)
    }

    pub fn render_obsidian_picker(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let picker = self.quiet.obsidian_picker.as_ref()?;
        let p = self.palette;
        let loading = picker.loading;
        let vaults = picker.vaults.clone();
        let close_hover = self.hover_value("obp:close");

        let mut body = v_flex()
            .id("obp:body")
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scrollbar()
            .px(px(20.))
            .py(px(14.))
            .gap(px(8.));

        if loading {
            body = body.child(
                h_flex()
                    .h(px(120.))
                    .items_center()
                    .justify_center()
                    .gap(px(8.))
                    .child(icon_el(IconName::LoaderCircle, 16., p.text_tertiary))
                    .child(
                        div()
                            .text_size(px(metrics::TEXT_CAPTION))
                            .text_color(p.text_secondary)
                            .child("正在读取本机 Obsidian 库…"),
                    ),
            );
        } else if vaults.is_empty() {
            body = body.child(
                v_flex()
                    .h(px(150.))
                    .items_center()
                    .justify_center()
                    .gap(px(8.))
                    .child(icon_el(IconName::Gem, 26., p.text_tertiary))
                    .child(
                        div()
                            .text_size(px(metrics::TEXT_BODY))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.text)
                            .child("没有发现本机 Obsidian 库"),
                    )
                    .child(
                        div()
                            .max_w(px(380.))
                            .text_center()
                            .text_size(px(metrics::TEXT_CAPTION))
                            .line_height(relative(metrics::LH_BODY))
                            .text_color(p.text_tertiary)
                            .child("请先在 Obsidian 中打开一个库，或直接手动选择库文件夹。"),
                    ),
            );
        } else {
            for (_ix, vault) in vaults.iter().enumerate() {
                let name = vault.name.clone();
                let root = vault.root.display().to_string();
                let available = vault.root.is_dir() && quiet_repo_available(&root);
                let imported = self.obsidian_vault_imported(vault);
                let attachment = if vault.attachment_missing {
                    vault
                        .attachment_folder
                        .as_deref()
                        .map(|raw| format!("附件目录「{raw}」未找到 · 将扫描整个库"))
                        .unwrap_or_else(|| "整个库".to_string())
                } else if let Some(rel) = vault.attachment_rel() {
                    format!("素材/附件目录 · {rel}")
                } else {
                    "未配置附件目录 · 扫描整个库".to_string()
                };
                let key = format!("obp:vault:{name}");
                let hover = self.hover_value(&key);
                let mut row = h_flex()
                    .id(key.clone())
                    .h(px(ROW_H))
                    .px(px(10.))
                    .gap(px(10.))
                    .rounded(px(RADIUS_CARD))
                    .bg(alpha_mul(p.hover, hover))
                    .items_center()
                    .when(!available, |d| d.opacity(0.55))
                    .child(
                        div()
                            .flex_shrink_0()
                            .w(px(30.))
                            .h(px(30.))
                            .rounded(px(7.))
                            .bg(p.subtle)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon_el(
                                IconName::Gem,
                                16.,
                                crate::ui::quiet_gallery_view::external_repo_color(
                                    ExternalRepoKind::Obsidian,
                                    None,
                                    &root,
                                ),
                            )),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(0.))
                            .gap(px(2.))
                            .child(
                                h_flex()
                                    .gap(px(6.))
                                    .items_center()
                                    .child(
                                        div()
                                            .text_size(px(13.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(p.text)
                                            .child(name.clone()),
                                    )
                                    .when(!available, |d| {
                                        d.child(
                                            div()
                                                .text_size(px(metrics::TEXT_BADGE))
                                                .text_color(p.danger)
                                                .child("目录不可用"),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(p.text_tertiary)
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .child(attachment),
                            )
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(p.text_tertiary)
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .child(root.clone()),
                            ),
                    )
                    .children(imported.then(|| {
                        div()
                            .flex_shrink_0()
                            .text_size(px(metrics::TEXT_BADGE))
                            .text_color(p.accent)
                            .child("已在侧栏")
                    }));
                if available {
                    row = row
                        .cursor_pointer()
                        .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                            this.set_hover_target(&key, if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener({
                            let vault = vault.clone();
                            move |this, _: &ClickEvent, window, cx| {
                                this.import_obsidian_vault(vault.clone(), window, cx);
                            }
                        }));
                }
                #[cfg(feature = "devtools")]
                if _ix == 0 {
                    row = row.child(crate::devtools::rect_probe(
                        self.devtools_hub.rects.obsidian_picker_first.clone(),
                    ));
                }
                body = body.child(row);
            }
        }

        let manual_hover = self.hover_value("obp:manual");
        let cancel_hover = self.hover_value("obp:cancel");
        let footer = h_flex()
            .flex_shrink_0()
            .h(px(56.))
            .px(px(20.))
            .gap(px(10.))
            .items_center()
            .border_t_1()
            .border_color(p.divider)
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .text_size(px(11.))
                    .text_color(p.text_tertiary)
                    .child("只读访问：仅读取图片，绝不写入、修改或删除库内原文件。"),
            )
            .child(
                div()
                    .id("obp:manual")
                    .h(px(28.))
                    .px(px(12.))
                    .rounded(px(RADIUS_CONTROL))
                    .bg(alpha_mul(p.hover, manual_hover))
                    .border_1()
                    .border_color(p.border)
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .text_size(px(12.))
                    .text_color(p.text_secondary)
                    .child("手动选择文件夹…")
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("obp:manual", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.pick_obsidian_vault_folder(cx);
                    })),
            )
            .child(
                div()
                    .id("obp:cancel")
                    .h(px(28.))
                    .px(px(14.))
                    .rounded(px(RADIUS_CONTROL))
                    .bg(alpha_mul(p.hover, cancel_hover))
                    .border_1()
                    .border_color(p.border)
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .text_size(px(12.))
                    .text_color(p.text_secondary)
                    .child("取消")
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("obp:cancel", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.close_obsidian_picker();
                        cx.notify();
                    })),
            );

        let shell_w = PICKER_W.min((self.viewport_w - 32.0).max(320.0));
        let shell_h = (self.viewport_h - 140.0).clamp(280.0, 560.0);
        let header = h_flex()
            .flex_shrink_0()
            .px(px(20.))
            .pt(px(16.))
            .pb(px(12.))
            .gap(px(12.))
            .items_start()
            .justify_between()
            .border_b_1()
            .border_color(p.divider)
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(3.))
                    .child(
                        div()
                            .text_size(px(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text)
                            .child("接入 Obsidian 仓库"),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(p.text_tertiary)
                            .child("自动定位库内默认素材/附件目录，只读浏览"),
                    ),
            )
            .child(
                div()
                    .id("obp:close")
                    .w(px(26.))
                    .h(px(26.))
                    .rounded(px(RADIUS_CONTROL))
                    .bg(alpha_mul(p.hover, close_hover))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(icon_el(IconName::X, 14., p.text_secondary))
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("obp:close", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.close_obsidian_picker();
                        cx.notify();
                    })),
            );

        let shell = v_flex()
            .relative()
            .w(px(shell_w))
            .h(px(shell_h))
            .rounded(px(RADIUS_DIALOG))
            .overflow_hidden()
            .bg(p.raised)
            .border_1()
            .border_color(p.border)
            .shadow(popup_shadow(p.is_dark))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_move(|_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(header)
            .child(body)
            .child(footer);

        Some(
            crate::ui::shared::modal_shell::frame()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_mouse_move(|_, _, cx| cx.stop_propagation())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.close_obsidian_picker();
                        cx.notify();
                    }),
                )
                .child(crate::ui::shared::modal_shell::backdrop(hsla(
                    0., 0., 0.04, 0.48,
                )))
                .child(crate::ui::shared::modal_shell::centered().child(shell)),
        )
    }
}
