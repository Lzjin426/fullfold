//! 「挂载外部文件夹」弹窗：定稿 v2 的 420px 单列 quiet_modal 同款外观。
//!
//! 覆盖四类本地图片/视频目录预设（Logseq assets / 思源 data/assets / 截图目录 /
//! Telegram 已另存）与任意文件夹；校验、扫描根解析与去重全部复用核心
//! [`fullfold_core::external_presets`]，这里只负责选择目录、展示人话提示与挂载接线。

use std::path::{Path, PathBuf};

use fullfold_core::config::settings::ExternalRepoKind;
use fullfold_core::external_presets::{FolderPreset, PresetError, ResolvedPresetDir};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::fields::{
    export_group, form_row, mono_switch, popover_check, popover_item_left, popover_row,
    popover_shell, primary_button, secondary_button, trigger_chevron, trigger_main, trigger_shell,
    TRIGGER_H, TRIGGER_PAD_X,
};
use super::theme::ExportStyle;
use crate::AppView;
use crate::palette::{RADIUS_DIALOG, alpha_mul};
use crate::ui::widgets::*;

/// 弹窗宽度（定稿 v2：420px 单列）。
pub(crate) const MOUNT_MODAL_W: f32 = 420.0;

/// 挂载弹窗根层 Esc 裁决：只退出最顶层（先收起来源预设下拉，再关闭弹窗）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MountEscapeAction {
    None,
    ClosePresetMenu,
    CloseDialog,
}

pub(crate) fn mount_escape_action(
    key: &str,
    held: bool,
    composing: bool,
    preset_menu_open: bool,
) -> MountEscapeAction {
    if composing || held || key != "escape" {
        return MountEscapeAction::None;
    }
    if preset_menu_open {
        MountEscapeAction::ClosePresetMenu
    } else {
        MountEscapeAction::CloseDialog
    }
}

/// 四类本地预设的默认图标色调（共享 palette hex 转换入口）。
pub(crate) fn preset_tint_hex(kind: ExternalRepoKind) -> &'static str {
    match kind {
        ExternalRepoKind::Logseq => "#6366F1",
        ExternalRepoKind::SiYuan => "#E11D48",
        ExternalRepoKind::Screenshots => "#10B981",
        ExternalRepoKind::Telegram => "#229ED9",
        _ => "#F59E0B",
    }
}

/// 两条防坑护栏开关的真实生效状态 `(是否开启, 是否允许用户切换)`：
/// - 跳过未下载的云端占位文件：本轮仅本地目录预设，不触发云端占位下载，恒为关闭且不可假切换；
/// - 网络盘断开时温和保留列表：四类预设离线时始终保留列表与重新连接，恒为开启。
pub(crate) fn guard_switches() -> [(bool, bool); 2] {
    [(false, false), (true, false)]
}

/// 「挂载外部文件夹」弹窗状态（仅存弹窗生命周期内）。
pub struct ExternalMountDialog {
    pub preset: FolderPreset,
    pub selected: Option<PathBuf>,
    pub resolved: Option<ResolvedPresetDir>,
    pub error: Option<PresetError>,
    pub name_input: Entity<InputState>,
    pub name_focused: bool,
    pub preset_menu_open: bool,
    pub _subs: Vec<Subscription>,
}

/// 来源预设的界面名称（i18n）。
pub(crate) fn preset_label(preset: FolderPreset) -> String {
    match preset {
        FolderPreset::Any => crate::i18n::t("任意文件夹").to_string(),
        FolderPreset::Logseq => crate::i18n::t("Logseq (assets/)").to_string(),
        FolderPreset::SiYuan => crate::i18n::t("思源笔记 (data/assets/)").to_string(),
        FolderPreset::Screenshots => crate::i18n::t("截图目录").to_string(),
        FolderPreset::Telegram => crate::i18n::t("Telegram 已另存").to_string(),
    }
}

/// 预设下方的一行克制说明。
pub(crate) fn preset_hint(preset: FolderPreset) -> String {
    match preset {
        FolderPreset::Any => crate::i18n::t("浏览目录中的图片与视频").to_string(),
        FolderPreset::Logseq => crate::i18n::t("仅浏览 Logseq 库的 assets/ 附件目录，不扫 pages / journals / db").to_string(),
        FolderPreset::SiYuan => crate::i18n::t("仅浏览思源的 data/assets/ 附件目录，不扫 storage 与内部数据").to_string(),
        FolderPreset::Screenshots => crate::i18n::t("选择本地截图保存文件夹").to_string(),
        FolderPreset::Telegram => crate::i18n::t("选择已另存到本地的图片/视频目录，不接客户端数据或缓存").to_string(),
    }
}

/// 目录选择器标题。
pub(crate) fn preset_pick_title(preset: FolderPreset) -> String {
    match preset {
        FolderPreset::Any => crate::i18n::t("选择要只读浏览的文件夹").to_string(),
        FolderPreset::Logseq => crate::i18n::t("选择 Logseq 库根或 assets 目录").to_string(),
        FolderPreset::SiYuan => crate::i18n::t("选择思源工作区、data 或 data/assets 目录").to_string(),
        FolderPreset::Screenshots => crate::i18n::t("选择截图文件夹").to_string(),
        FolderPreset::Telegram => crate::i18n::t("选择 Telegram 已另存的图片/视频目录").to_string(),
    }
}

/// 侧栏默认显示名（用户可在弹窗内改写）。
pub(crate) fn default_mount_name(preset: FolderPreset, resolved: &ResolvedPresetDir) -> String {
    match preset {
        FolderPreset::Logseq => crate::i18n::t("Logseq 素材").to_string(),
        FolderPreset::SiYuan => crate::i18n::t("思源素材").to_string(),
        FolderPreset::Screenshots => crate::i18n::t("截图目录").to_string(),
        FolderPreset::Telegram => crate::i18n::t("Telegram 已另存").to_string(),
        FolderPreset::Any => resolved
            .scan_root
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| crate::i18n::t("本机文件夹").to_string()),
    }
}

/// 纯校验入口：校验失败返回可翻译的人话错误。
pub(crate) fn validate_mount_selection(
    preset: FolderPreset,
    selected: &Path,
) -> Result<ResolvedPresetDir, PresetError> {
    fullfold_core::external_presets::validate_preset_dir(preset, selected)
}

/// 预设对应的仓库类型（任意文件夹 → 既有 Folder）。
pub(crate) fn mount_repo_kind(preset: FolderPreset) -> ExternalRepoKind {
    preset.repo_kind()
}

impl AppView {
    /// 从侧栏「+」菜单打开挂载弹窗；`preset` 决定默认来源预设。
    pub fn open_external_mount_dialog(
        &mut self,
        preset: FolderPreset,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dismiss_transient_overlays();
        // 菜单行点击后焦点随菜单移除，先交还根层保证 Esc/Tab 立即可达。
        self.grid_focus.focus(window, cx);
        self.quiet.repo_picker = None;
        self.quiet.obsidian_picker = None;
        let name_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(crate::i18n::t("侧栏显示名")));
        let sub = cx.subscribe_in(
            &name_input,
            window,
            |this, _ent, ev: &InputEvent, _, cx| {
                if let Some(dialog) = this.quiet.external_mount.as_mut() {
                    if matches!(ev, InputEvent::Focus) {
                        dialog.name_focused = true;
                    } else if matches!(ev, InputEvent::Blur) {
                        dialog.name_focused = false;
                    }
                }
                cx.notify();
            },
        );
        #[cfg(feature = "devtools")]
        crate::devtools::forget_named_rects_prefix("mount:");
        self.quiet.external_mount = Some(ExternalMountDialog {
            preset,
            selected: None,
            resolved: None,
            error: None,
            name_input,
            name_focused: false,
            preset_menu_open: false,
            _subs: vec![sub],
        });
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        cx.notify();
    }

    pub fn close_external_mount_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.quiet.external_mount.take().is_some() {
            #[cfg(feature = "devtools")]
            {
                self.dev_dirty = true;
                crate::devtools::forget_named_rects_prefix("mount:");
            }
            // 关闭后焦点不能悬空在已卸载的名称输入框/菜单行上：归还根层，Esc/快捷键立即可达。
            self.grid_focus.focus(window, cx);
            cx.notify();
        }
    }

    /// 根层键盘：挂载弹窗打开时独占全部按键；Esc 只退顶层（预设下拉→弹窗）并归还根焦点。
    pub(crate) fn handle_external_mount_modal_key(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(menu_open) = self
            .quiet
            .external_mount
            .as_ref()
            .map(|dialog| dialog.preset_menu_open)
        else {
            return false;
        };
        match mount_escape_action(ev.keystroke.key.as_str(), ev.is_held, false, menu_open) {
            MountEscapeAction::ClosePresetMenu => {
                if let Some(dialog) = self.quiet.external_mount.as_mut() {
                    dialog.preset_menu_open = false;
                }
                cx.notify();
            }
            MountEscapeAction::CloseDialog => self.close_external_mount_dialog(window, cx),
            MountEscapeAction::None => {}
        }
        true
    }

    /// 选择目录并按当前预设校验：结构不符/缺失给可读提示，允许重新手选。
    pub fn pick_external_mount_dir(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(preset) = self.quiet.external_mount.as_ref().map(|d| d.preset) else {
            return;
        };
        #[cfg(feature = "devtools")]
        if let Some(path) = self.devtools_hub.pending_mount_pick.take() {
            self.apply_external_mount_selection(preset, PathBuf::from(path), window, cx);
            return;
        }
        let title = preset_pick_title(preset);
        cx.spawn(async move |this, cx| {
            let Some(path) = crate::pick::folder(&title).await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.apply_external_mount_selection(preset, path, window, cx);
            });
        })
        .detach();
    }

    /// 落定一次目录选择（或切换预设时重新校验）。
    pub fn apply_external_mount_selection(
        &mut self,
        preset: FolderPreset,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(dialog) = self.quiet.external_mount.as_mut() else {
            return;
        };
        dialog.selected = Some(path.clone());
        dialog.preset_menu_open = false;
        match validate_mount_selection(preset, &path) {
            Ok(resolved) => {
                dialog.resolved = Some(resolved.clone());
                dialog.error = None;
                let default_name = default_mount_name(preset, &resolved);
                dialog.name_input.update(cx, |input, cx| {
                    input.set_value(default_name, window, cx);
                });
            }
            Err(err) => {
                dialog.resolved = None;
                dialog.error = Some(err);
            }
        }
        cx.notify();
    }

    /// 切换来源预设：已选目录按新预设重新校验，不保留过期扫描根。
    pub fn set_external_mount_preset(
        &mut self,
        preset: FolderPreset,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(dialog) = self.quiet.external_mount.as_mut() else {
            return;
        };
        dialog.preset = preset;
        dialog.preset_menu_open = false;
        dialog.error = None;
        dialog.resolved = None;
        let selected = dialog.selected.clone();
        cx.notify();
        if let Some(path) = selected {
            self.apply_external_mount_selection(preset, path, window, cx);
        }
    }

    /// 提交挂载：再次校验 + 同物理目录去重 + 持久化；只读，不写源目录。
    pub fn submit_external_mount(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = self.quiet.external_mount.as_ref() else {
            return;
        };
        let preset = dialog.preset;
        let Some(selected) = dialog.selected.clone() else {
            if let Some(dialog) = self.quiet.external_mount.as_mut() {
                dialog.error = Some(PresetError::Missing);
            }
            cx.notify();
            return;
        };
        let resolved = match validate_mount_selection(preset, &selected) {
            Ok(resolved) => resolved,
            Err(err) => {
                if let Some(dialog) = self.quiet.external_mount.as_mut() {
                    dialog.resolved = None;
                    dialog.error = Some(err);
                }
                cx.notify();
                return;
            }
        };
        let name = dialog.name_input.read(cx).value().trim().to_string();
        let name = if name.is_empty() {
            default_mount_name(preset, &resolved)
        } else {
            name
        };
        let path = resolved.scan_root.display().to_string();
        let kind = mount_repo_kind(preset);
        // 同一物理目录（含大小写 / 相对路径 / junction / `\\?\` 前缀变体）必须识别为重复挂载。
        let duplicate = self
            .quiet
            .repos
            .iter()
            .find(|repo| repo.id == crate::ui::quiet_gallery_view::quiet_repo_id(&path))
            .map(|repo| (repo.kind, repo.name.clone()));
        if let Some((existing_kind, existing_name)) = duplicate {
            let existing_label = crate::state::external_search::repo_kind_label(existing_kind);
            let wanted_label = crate::state::external_search::repo_kind_label(kind);
            self.close_external_mount_dialog(window, cx);
            self.show_notice(if existing_kind == kind {
                crate::i18n::tf(
                    "该路径已作为「{existing}」挂载，未重复接入",
                    &[("existing", format!("{existing_name}（{existing_label}）"))],
                )
            } else {
                crate::i18n::tf(
                    "该路径已作为「{existing}」挂载，未接入为「{wanted}」；请先移除原有挂载",
                    &[("existing", existing_label), ("wanted", wanted_label)],
                )
            });
            cx.notify();
            return;
        }
        self.close_external_mount_dialog(window, cx);
        self.import_external_repo(kind, name, path, window, cx);
    }

    /// 弹窗渲染：420px 单列、卡片两行（目录 / 名称）+ 来源预设下拉 + 两条护栏 + 只读声明。
    pub fn render_external_mount_dialog(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let dialog = self.quiet.external_mount.as_ref()?;
        let preset = dialog.preset;
        let selected = dialog.selected.clone();
        let error = dialog.error;
        let resolved = dialog.resolved.clone();
        let preset_menu_open = dialog.preset_menu_open;
        let name_input = dialog.name_input.clone();
        let p = self.palette;
        let s = ExportStyle::for_palette(p.is_dark);

        // ---- 卡片：目录 / 名称 ----
        let dir_hover = self.hover_value("mount:dir");
        let (dir_label, dir_muted) = match selected.as_ref() {
            Some(path) => (
                resolved
                    .as_ref()
                    .map(|r| r.scan_root.display().to_string())
                    .unwrap_or_else(|| path.display().to_string()),
                false,
            ),
            None => (crate::i18n::t("选择文件夹…").to_string(), true),
        };
        let mut dir_trigger = trigger_shell(&s, "mount:dir", false, true, dir_hover)
            .child(trigger_main(
                &s,
                icon_el(IconName::Folder, 15., s.text3),
                dir_label,
                dir_muted,
            ));
        #[cfg(feature = "devtools")]
        {
            dir_trigger = dir_trigger
                .relative()
                .child(crate::devtools::named_rect_probe("mount:dir"));
        }
        let dir_trigger = dir_trigger
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("mount:dir", if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.pick_external_mount_dir(window, cx);
            }));
        let mut choose_btn = div()
            .id("mount:choose")
            .flex_shrink_0()
            .h(px(26.))
            .px(px(6.))
            .rounded(px(6.))
            .flex()
            .items_center()
            .text_size(px(12.))
            .text_color(s.accent)
            .cursor_pointer()
            .child(crate::i18n::t("选择"));
        #[cfg(feature = "devtools")]
        {
            choose_btn = choose_btn
                .relative()
                .child(crate::devtools::named_rect_probe("mount:choose"));
        }
        let dir_row = form_row(
            &s,
            crate::i18n::t("目录"),
            h_flex()
                .flex_1()
                .min_w(px(0.))
                .gap(px(2.))
                .items_center()
                .child(dir_trigger)
                .child(choose_btn.on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.pick_external_mount_dir(window, cx);
                }))),
        );
        let mut name_field = h_flex()
            .flex_1()
            .min_w(px(0.))
            .h(px(TRIGGER_H))
            .px(px(TRIGGER_PAD_X))
            .items_center()
            .text_size(px(13.))
            .text_color(s.text)
            .child(Input::new(&name_input).appearance(false));
        #[cfg(feature = "devtools")]
        {
            name_field = name_field
                .relative()
                .child(crate::devtools::named_rect_probe("mount:name"));
        }
        let name_row = form_row(&s, crate::i18n::t("名称"), name_field);
        let card = export_group(&s).child(dir_row).child(name_row);

        // ---- 来源预设下拉 ----
        let preset_hover = self.hover_value("mount:preset");
        let preset_row = h_flex()
            .relative()
            .items_center()
            .gap(px(6.))
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(s.text3)
                    .child(crate::i18n::t("来源预设")),
            )
            .child({
                let mut preset_btn = h_flex()
                    .id("mount:preset")
                    .h(px(26.))
                    .px(px(6.))
                    .gap(px(4.))
                    .rounded(px(6.))
                    .items_center()
                    .cursor_pointer()
                    .bg(alpha_mul(s.hover, preset_hover))
                    .text_size(px(11.5))
                    .text_color(s.text2)
                    .child(preset_label(preset))
                    .child(trigger_chevron(&s, preset_menu_open));
                #[cfg(feature = "devtools")]
                {
                    preset_btn = preset_btn
                        .relative()
                        .child(crate::devtools::named_rect_probe("mount:preset"));
                }
                preset_btn
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("mount:preset", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        if let Some(dialog) = this.quiet.external_mount.as_mut() {
                            dialog.preset_menu_open = !dialog.preset_menu_open;
                        }
                        cx.notify();
                    }))
            })
            .when(preset_menu_open, |row| {
                let mut list = v_flex().w_full();
                for option in FolderPreset::ALL {
                    let key = format!("mount:preset:{}", option.as_str());
                    let hover = self.hover_value(&key);
                    let active = option == preset;
                    let mut row = popover_row(&s, &key, active, hover, false)
                        .child(popover_item_left(
                            &s,
                            icon_el(IconName::Folder, 14., s.text3),
                            preset_label(option),
                            active,
                        ))
                        .when(active, |d| d.child(popover_check(&s)));
                    #[cfg(feature = "devtools")]
                    {
                        row = row.child(crate::devtools::named_rect_probe(&key));
                    }
                    list = list.child(
                        row.on_hover(cx.listener(move |this, h: &bool, _, cx| {
                                this.set_hover_target(&key, if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.set_external_mount_preset(option, window, cx);
                            })),
                    );
                }
                row.child(
                    popover_shell(&s)
                        .top(px(32.))
                        .left(px(60.))
                        .child(list),
                )
            });

        // ---- 护栏开关：只展示真实生效状态，不提供无效果的假切换 ----
        let mut options = v_flex().w_full().gap(px(2.)).pt(px(8.)).px(px(8.));
        let guards = guard_switches();
        let guard_rows = [
            (
                "mount:skip-cloud",
                crate::i18n::t("跳过未下载的云端占位文件").to_string(),
                crate::i18n::t("本地目录暂不涉及云端占位下载（未启用）").to_string(),
                guards[0].0,
            ),
            (
                "mount:keep-offline",
                crate::i18n::t("网络盘断开时温和保留列表").to_string(),
                crate::i18n::t("已默认开启：离线时保留列表并支持重新连接").to_string(),
                guards[1].0,
            ),
        ];
        for (id, title, sub, on) in guard_rows {
            let mut row = h_flex()
                .id(id.to_string())
                .w_full()
                .min_h(px(38.))
                .py(px(6.))
                .items_center()
                .justify_between()
                .child(
                    v_flex()
                        .flex_1()
                        .min_w(px(0.))
                        .gap(px(2.))
                        .child(div().text_size(px(12.5)).text_color(s.text).child(title))
                        .when(!sub.is_empty(), |d| {
                            d.child(div().text_size(px(11.5)).text_color(s.text3).child(sub))
                        }),
                )
                .child(mono_switch(&s, on));
            #[cfg(feature = "devtools")]
            {
                row = row
                    .relative()
                    .child(crate::devtools::named_rect_probe(id));
            }
            options = options.child(row);
        }

        let error_block = error.map(|err| {
            let mut block = with_hairline_border(
                h_flex()
                    .w_full()
                    .gap(px(8.))
                    .items_start()
                    .p(px(10.))
                    .rounded(px(9.))
                    .bg(alpha_mul(p.danger, 0.10)),
                alpha_mul(p.danger, 0.28),
            )
                .child(icon_el(IconName::CircleAlert, 14., p.danger))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .text_size(px(11.5))
                        .line_height(relative(1.5))
                        .text_color(p.danger)
                        .child(crate::i18n::t(err.message())),
                );
            #[cfg(feature = "devtools")]
            {
                block = block
                    .relative()
                    .child(crate::devtools::named_rect_probe("mount:error"));
            }
            block
        });

        let body = v_flex()
            .id("mount:body")
            .flex_1()
            .min_h(px(0.))
            .gap(px(4.))
            .px(px(6.))
            .child(card)
            .child(
                v_flex()
                    .relative()
                    .px(px(8.))
                    .pt(px(8.))
                    .pb(px(4.))
                    .gap(px(4.))
                    .child(preset_row)
                    .child(
                        div()
                            .min_h(px(24.))
                            .text_size(px(11.5))
                            .line_height(relative(1.45))
                            .text_color(s.text3)
                            .child(preset_hint(preset)),
                    ),
            )
            .children(error_block)
            .child(options);

        // ---- 底栏：只读声明 + 取消 / 挂载 ----
        let cancel_hover = self.hover_value("mount:cancel");
        let submit_hover = self.hover_value("mount:submit");
        let can_submit = resolved.is_some();
        let footer = h_flex()
            .flex_shrink_0()
            .px(px(8.))
            .pt(px(14.))
            .pb(px(2.))
            .gap(px(10.))
            .items_center()
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .text_size(px(11.5))
                    .text_color(s.text3)
                    .child(crate::i18n::t("仅只读浏览，不改动原文件")),
            )
            .child(
                secondary_button(&s, "mount:cancel", cancel_hover, true)
                    .child(crate::i18n::t("取消"))
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("mount:cancel", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.close_external_mount_dialog(window, cx);
                    })),
            )
            .child(
                primary_button(&s, "mount:submit", submit_hover, can_submit)
                    .child(crate::i18n::t("挂载"))
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("mount:submit", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.submit_external_mount(window, cx);
                    })),
            );

        let header = h_flex()
            .flex_shrink_0()
            .h(px(46.))
            .px(px(6.))
            .gap(px(12.))
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(s.text)
                    .child(crate::i18n::t("挂载外部文件夹")),
            )
            .child({
                let mut close_btn = with_hairline_border_stateful(
                    div()
                        .id("mount:close")
                        .w(px(24.))
                        .h(px(24.))
                        .rounded(px(12.)),
                    s.border_soft,
                )
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .child(icon_el(IconName::X, 13., s.text2));
                #[cfg(feature = "devtools")]
                {
                    close_btn = close_btn
                        .relative()
                        .child(crate::devtools::named_rect_probe("mount:close"));
                }
                close_btn.on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.close_external_mount_dialog(window, cx);
                }))
            });

        let shell_w = MOUNT_MODAL_W.min((self.viewport_w - 32.0).max(320.0));
        let mut shell = v_flex()
            .relative()
            .w(px(shell_w))
            .max_h(px((self.viewport_h - 80.0).max(280.)))
            .p(px(12.))
            .rounded(px(RADIUS_DIALOG))
            .bg(s.modal_bg)
            .shadow(s.dialog_shadow.clone())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_move(|_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                let Some(menu_open) = this
                    .quiet
                    .external_mount
                    .as_ref()
                    .map(|d| d.preset_menu_open)
                else {
                    return;
                };
                match mount_escape_action(
                    ev.keystroke.key.as_str(),
                    ev.is_held,
                    false,
                    menu_open,
                ) {
                    MountEscapeAction::None => {}
                    MountEscapeAction::ClosePresetMenu => {
                        cx.stop_propagation();
                        if let Some(dialog) = this.quiet.external_mount.as_mut() {
                            dialog.preset_menu_open = false;
                        }
                        cx.notify();
                    }
                    MountEscapeAction::CloseDialog => {
                        cx.stop_propagation();
                        this.close_external_mount_dialog(window, cx);
                    }
                }
            }))
            .child(header)
            .child(body)
            .child(footer);
        #[cfg(feature = "devtools")]
        {
            shell = shell.child(crate::devtools::named_rect_probe("mount:dialog"));
        }

        Some(
            crate::ui::shared::modal_shell::frame()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_mouse_move(|_, _, cx| cx.stop_propagation())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        this.close_external_mount_dialog(window, cx);
                    }),
                )
                .child(crate::ui::shared::modal_shell::backdrop(s.scrim))
                .child(crate::ui::shared::modal_shell::top_centered(16.).child(shell)),
        )
    }
}
