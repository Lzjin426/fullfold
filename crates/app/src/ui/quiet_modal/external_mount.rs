//! 「挂载本机文件夹」弹窗：420px 单列 quiet_modal 同款外观。
//!
//! 按菜单入口固定来源类型（任意文件夹 / Logseq assets / 思源 data/assets / 截图目录 /
//! Telegram 已另存）；校验、扫描根解析与去重全部复用核心
//! [`fullfold_core::external_presets`]，这里只负责选择目录、展示人话提示与挂载接线。

use std::path::{Path, PathBuf};

use fullfold_core::config::settings::ExternalRepoKind;
use fullfold_core::external_presets::{FolderPreset, PresetError, ResolvedPresetDir};
use fullfold_core::external_registry::{
    LocalPresetCandidate, PresetDiscoveryError, preset_supports_discovery,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

use super::connect_dialog::{
    CONNECT_MODAL_W, ConnectDialogProps, ConnectDialogTarget, connect_empty_block,
    connect_error_block, connect_list_card, connect_loading_row,
};
use super::fields::{
    export_group, form_row, trigger_main, trigger_shell, TRIGGER_H, TRIGGER_PAD_X,
};
use super::theme::ExportStyle;
use crate::AppView;
use crate::bg::Job;
use crate::palette::alpha_mul;
use crate::ui::widgets::*;

/// 弹窗宽度（与统一接入弹窗共用同一真相源）。
pub(crate) const MOUNT_MODAL_W: f32 = CONNECT_MODAL_W;
const CANDIDATE_ROW_H: f32 = 52.0;

/// 挂载弹窗根层 Esc 裁决：组字或长按期间不关闭，其余 Esc 关闭弹窗并交还根焦点。
pub(crate) fn mount_escape_closes(key: &str, held: bool, composing: bool) -> bool {
    !(composing || held) && key == "escape"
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

/// 「挂载本机文件夹」弹窗状态（仅存弹窗生命周期内）。
pub struct ExternalMountDialog {
    pub preset: FolderPreset,
    pub selected: Option<PathBuf>,
    pub resolved: Option<ResolvedPresetDir>,
    pub error: Option<PresetError>,
    pub name_input: Entity<InputState>,
    pub name_focused: bool,
    pub loading: bool,
    pub candidates: Vec<LocalPresetCandidate>,
    pub discovery_error: Option<PresetDiscoveryError>,
    pub _subs: Vec<Subscription>,
}

/// 按来源类型呈现的弹窗标题（i18n）。
pub(crate) fn preset_title(preset: FolderPreset) -> String {
    match preset {
        FolderPreset::Any => crate::i18n::t("接入本机文件夹").to_string(),
        FolderPreset::Logseq => crate::i18n::t("接入 Logseq 仓库").to_string(),
        FolderPreset::SiYuan => crate::i18n::t("接入思源笔记").to_string(),
        FolderPreset::Screenshots => crate::i18n::t("接入截图目录").to_string(),
        FolderPreset::Telegram => crate::i18n::t("接入 Telegram 已另存目录").to_string(),
    }
}

/// 预设下方的一行克制说明。
pub(crate) fn preset_hint(preset: FolderPreset) -> String {
    match preset {
        FolderPreset::Any => crate::i18n::t("浏览目录中的图片与视频").to_string(),
        FolderPreset::Logseq => crate::i18n::t("仅浏览 Logseq 库的 assets/ 附件目录，不扫 pages / journals / db").to_string(),
        FolderPreset::SiYuan => crate::i18n::t("仅浏览思源 data/assets/，不扫内部数据").to_string(),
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
    /// 从侧栏「+」菜单打开挂载弹窗；`preset` 固定本次挂载类型。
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
            |_this, _ent, ev: &InputEvent, _, cx| {
                if matches!(ev, InputEvent::Focus | InputEvent::Blur) {
                    cx.notify();
                }
            },
        );
        #[cfg(feature = "devtools")]
        crate::devtools::forget_named_rects_prefix("mount:");
        let discovery = preset_supports_discovery(preset);
        self.quiet.external_mount = Some(ExternalMountDialog {
            preset,
            selected: None,
            resolved: None,
            error: None,
            name_input,
            name_focused: false,
            loading: discovery,
            candidates: Vec::new(),
            discovery_error: None,
            _subs: vec![sub],
        });
        if discovery {
            self.bg.send(Job::ExternalPresetDiscover(preset));
        }
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        cx.notify();
    }

    /// 本机登记候选落地：只填充当前弹窗的候选列表，不覆盖用户已手选/自定义状态。
    pub fn handle_external_mount_candidates(
        &mut self,
        preset: FolderPreset,
        result: Result<Vec<LocalPresetCandidate>, PresetDiscoveryError>,
    ) {
        let Some(dialog) = self.quiet.external_mount.as_mut() else {
            return;
        };
        if dialog.preset != preset || !preset_supports_discovery(preset) {
            return;
        }
        dialog.loading = false;
        match result {
            Ok(candidates) => {
                dialog.candidates = candidates;
                dialog.discovery_error = None;
            }
            Err(err) => {
                dialog.candidates.clear();
                dialog.discovery_error = Some(err);
            }
        }
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
    }

    /// 点选自动发现候选：只更新选择与默认显示名，等待用户点「接入」确认。
    ///
    /// 再次点击当前已选候选时保留用户改写过的名称，不重置输入框。
    pub fn select_external_mount_candidate(
        &mut self,
        selector: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(dialog) = self.quiet.external_mount.as_ref() else {
            return false;
        };
        let preset = dialog.preset;
        let selector = selector.trim();
        let chosen = selector
            .parse::<usize>()
            .ok()
            .and_then(|ix| dialog.candidates.get(ix))
            .or_else(|| {
                dialog.candidates.iter().find(|candidate| {
                    candidate.root.display().to_string() == selector
                        || candidate.scan_root.display().to_string() == selector
                        || candidate.name == selector
                })
            })
            .cloned();
        let Some(candidate) = chosen else {
            return false;
        };
        let resolved = ResolvedPresetDir {
            scan_root: candidate.scan_root.clone(),
            selected_root: candidate.root.clone(),
            preset,
        };
        let Some(dialog) = self.quiet.external_mount.as_mut() else {
            return false;
        };
        let unchanged = dialog.resolved.as_ref().is_some_and(|current| {
            current.selected_root == resolved.selected_root
                && current.scan_root == resolved.scan_root
        });
        dialog.selected = Some(candidate.root.clone());
        dialog.resolved = Some(resolved.clone());
        dialog.error = None;
        if !unchanged {
            let default_name = default_mount_name(preset, &resolved);
            dialog.name_input.update(cx, |input, cx| {
                input.set_value(default_name, window, cx);
            });
        }
        cx.notify();
        true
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

    /// 根层键盘：挂载弹窗打开时独占全部按键；Esc 关闭弹窗并归还根焦点，不让按键穿透背景。
    pub(crate) fn handle_external_mount_modal_key(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.quiet.external_mount.is_none() {
            return false;
        }
        let composing = self.any_input_composing(cx);
        if mount_escape_closes(ev.keystroke.key.as_str(), ev.is_held, composing) {
            self.close_external_mount_dialog(window, cx);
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

    /// 落定一次目录选择并按入口固定类型校验。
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

    /// 统一接入弹窗正文：卡片两行（目录 / 名称）+ 按需错误块，壳由共享组件负责。
    pub fn render_external_mount_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let dialog = self.quiet.external_mount.as_ref()?;
        let preset = dialog.preset;
        let selected = dialog.selected.clone();
        let error = dialog.error;
        let resolved = dialog.resolved.clone();
        let loading = dialog.loading;
        let candidates = dialog.candidates.clone();
        let discovery_error = dialog.discovery_error;
        let name_input = dialog.name_input.clone();
        // 焦点只认真实 InputState 焦点句柄；事件订阅只负责触发重绘，避免状态滞后或伪造。
        let name_focused = name_input.read(cx).focus_handle(cx).is_focused(window);
        let focus_changed = dialog.name_focused != name_focused;
        if focus_changed {
            if let Some(dialog) = self.quiet.external_mount.as_mut() {
                dialog.name_focused = name_focused;
            }
            #[cfg(feature = "devtools")]
            {
                self.dev_dirty = true;
            }
        }
        let p = self.palette;
        let s = ExportStyle::for_palette(p.is_dark);

        // ---- 自动发现（仅 Logseq 文件版 / 思源）：候选列表 + 紧凑空态/加载/错误 ----
        let mut discovery_block = None;
        if preset_supports_discovery(preset) {
            let (loading_label, empty_title, empty_detail) = match preset {
                FolderPreset::Logseq => (
                    crate::i18n::t("正在读取本机 Logseq 图谱…"),
                    crate::i18n::t("未检测到本机 Logseq 图谱"),
                    crate::i18n::t("可先打开 Logseq 文件版图谱，或手动选择文件夹。"),
                ),
                FolderPreset::SiYuan => (
                    crate::i18n::t("正在读取本机思源工作空间…"),
                    crate::i18n::t("未检测到本机思源工作空间"),
                    crate::i18n::t("可先打开思源工作空间，或手动选择文件夹。"),
                ),
                _ => ("", "", ""),
            };
            discovery_block = Some(if loading {
                connect_loading_row(&s, loading_label)
            } else if discovery_error.is_some() || candidates.is_empty() {
                if discovery_error.is_some() {
                    div().w_full()
                } else {
                    connect_empty_block(&s, preset.repo_kind(), empty_title, empty_detail)
                }
            } else {
                let kind = preset.repo_kind();
                let mut list = v_flex().w_full().gap(px(2.));
                for (ix, candidate) in candidates.iter().enumerate() {
                    let key = format!("mount:candidate:{ix}");
                    let active = resolved
                        .as_ref()
                        .is_some_and(|current| current.selected_root == candidate.root);
                    let scan_root = candidate.scan_root.display().to_string();
                    let imported = self
                        .quiet
                        .repos
                        .iter()
                        .any(|repo| repo.id == crate::ui::quiet_gallery_view::quiet_repo_id(&scan_root));
                    let hover = self.hover_value(&key);
                    let name = candidate.name.clone();
                    let root_text = candidate.root.display().to_string();
                    let pending = candidate.needs_confirmation;
                    let icon_color = if active {
                        s.accent
                    } else {
                        crate::ui::quiet_gallery_view::external_repo_color(kind, None, &root_text)
                    };
                    let mut row = h_flex()
                        .id(key.clone())
                        .h(px(CANDIDATE_ROW_H))
                        .px(px(10.))
                        .gap(px(10.))
                        .rounded(px(8.))
                        .bg(if active {
                            s.sel_bg
                        } else {
                            alpha_mul(s.hover, hover)
                        })
                        .items_center()
                        .child(
                            div()
                                .flex_shrink_0()
                                .w(px(30.))
                                .h(px(30.))
                                .rounded(px(8.))
                                .bg(s.key_bg)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(crate::ui::quiet_gallery_view::external_repo_icon(
                                    kind,
                                    16.,
                                    icon_color,
                                    1.0,
                                    s.is_dark,
                                )),
                        )
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w(px(0.))
                                .gap(px(2.))
                                .child(
                                    div()
                                        .text_size(px(13.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(s.text)
                                        .child(name),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(s.text3)
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .child(root_text.clone()),
                                ),
                        )
                        .children(pending.then(|| {
                            div()
                                .flex_shrink_0()
                                .h(px(17.))
                                .px(px(6.))
                                .rounded(px(5.))
                                .flex()
                                .items_center()
                                .bg(s.key_bg)
                                .text_size(px(10.))
                                .text_color(s.accent)
                                .child(crate::i18n::t("待确认"))
                        }))
                        .children(imported.then(|| {
                            div()
                                .flex_shrink_0()
                                .h(px(17.))
                                .px(px(6.))
                                .rounded(px(5.))
                                .flex()
                                .items_center()
                                .bg(s.key_bg)
                                .text_size(px(10.))
                                .text_color(s.text2)
                                .child(crate::i18n::t("已在侧栏"))
                        }))
                        .children(active.then(|| icon_el(IconName::Check, 14., s.accent)));
                    #[cfg(feature = "devtools")]
                    {
                        row = row.child(crate::devtools::named_rect_probe(&key));
                    }
                    let root_click = root_text;
                    row = row
                        .cursor_pointer()
                        .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                            this.set_hover_target(&key, if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.select_external_mount_candidate(&root_click, window, cx);
                        }));
                    list = list.child(row);
                }
                connect_list_card(&s).child(list)
            });
        }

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
                .child(crate::devtools::named_rect_probe("mount:choose"))
                .child(crate::devtools::named_rect_probe("mount:manual"));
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
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _: &MouseDownEvent, window, cx| {
                if let Some(dialog) = this.quiet.external_mount.as_ref() {
                    let fh = dialog.name_input.read(cx).focus_handle(cx);
                    if !fh.is_focused(window) {
                        fh.focus(window, cx);
                    }
                }
            }))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .child(Input::new(&name_input).appearance(false)),
            );
        #[cfg(feature = "devtools")]
        {
            name_field = name_field
                .relative()
                .child(crate::devtools::named_rect_probe("mount:name"));
        }
        let name_row = form_row(&s, crate::i18n::t("名称"), name_field);
        let card = export_group(&s).child(dir_row).child(name_row);
        let shown_error = error
            .map(|err| crate::i18n::t(err.message()).to_string())
            .or_else(|| {
                resolved
                    .is_none()
                    .then_some(discovery_error)
                    .flatten()
                    .map(|err| crate::i18n::t(err.message()).to_string())
            });
        let error_block =
            shown_error.map(|message| connect_error_block(&p, "mount:error", &message));
        let body = v_flex()
            .w_full()
            .gap(px(8.))
            .children(discovery_block)
            .child(card)
            .children(error_block);
        Some(self.render_connect_dialog(
            cx,
            ConnectDialogProps {
                target: ConnectDialogTarget::ExternalMount,
                kind: preset.repo_kind(),
                title: preset_title(preset),
                hint: preset_hint(preset),
                readonly_notice: crate::i18n::t("仅只读浏览，不改动原文件").to_string(),
                confirm_enabled: resolved.is_some(),
            },
            body,
        ))
    }
}
