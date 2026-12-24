//! 阅读器原位视频右键 / `···` 菜单：内容模型、自适应宽度与原生 WebView 避让几何。
//!
//! 菜单渲染、遮挡矩阵豁免与 `clip_rects` 避让全部从这里取同一份计划：
//! - `context_menu_occludes_webview`：播放中的 InlineVideo 菜单不触发停播退回封面；
//! - `build_inline_video_menu_plan`：按真实标签与图标/字节副文案计算宽度与高度；
//! - `place_inline_video_menu`：统一夹紧定位，渲染与排除矩形同源。

use std::path::PathBuf;

use gpui_kit::assets::IconName;

use super::*;
use crate::api::ItemId;
use crate::bg::Job;
use crate::platform::webview::LogicalRect;
use crate::state::video::VideoKey;
use crate::ui::menu::{
    fitted_menu_width, menu_est_height, menu_item, menu_item_content_width,
};
use crate::ui::metrics::menu as m;
use crate::{ContextMenu, ContextMenuKind};

/// InlineVideo 菜单动作：渲染闭包与「是否需要停播」的语义单一来源。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InlineVideoMenuAction {
    Stop,
    Reveal,
    OpenSystemPlayer,
    Redownload,
    Download,
    CopyLink,
    Trim,
}

impl InlineVideoMenuAction {
    /// 点击后必须停止当前内嵌播放的动作（收起 / 外放 / 重下 / 删本地）。
    pub(crate) fn stops_playback(self) -> bool {
        matches!(
            self,
            Self::Stop | Self::OpenSystemPlayer | Self::Redownload | Self::Trim
        )
    }

    fn key(self) -> &'static str {
        match self {
            Self::Stop => "ctx:iv:stop",
            Self::Reveal => "ctx:iv:reveal",
            Self::OpenSystemPlayer => "ctx:iv:sys",
            Self::Redownload => "ctx:iv:redl",
            Self::Download => "ctx:iv:dl",
            Self::CopyLink => "ctx:iv:copy",
            Self::Trim => "ctx:iv:trim",
        }
    }

    fn icon(self) -> IconName {
        match self {
            Self::Stop => IconName::Minimize2,
            Self::Reveal => IconName::FolderOpen,
            Self::OpenSystemPlayer => IconName::Video,
            Self::Redownload | Self::Download => IconName::Download,
            Self::CopyLink => IconName::Link,
            Self::Trim => IconName::Trash,
        }
    }

    fn danger(self) -> bool {
        matches!(self, Self::Trim)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct InlineVideoMenuRow {
    pub action: InlineVideoMenuAction,
    pub label: String,
}

/// InlineVideo 菜单的纯布局计划（宽度 / 高度 / 分块行），供渲染与排除矩形共用。
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct InlineVideoMenuPlan {
    pub blocks: Vec<Vec<InlineVideoMenuRow>>,
    pub width: f32,
    pub height: f32,
}

/// 菜单放置结果（逻辑像素）：与 `render_context_menu` 实际落位一致。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct InlineVideoMenuPlacement {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub max_h: f32,
}

fn video_matches(active_video: Option<&VideoKey>, item_id: &str, video_id: &str) -> bool {
    active_video.is_some_and(|(aid, avid)| aid.as_str() == item_id && avid.as_str() == video_id)
}

fn row(action: InlineVideoMenuAction, label: String) -> InlineVideoMenuRow {
    InlineVideoMenuRow { action, label }
}

/// 按当前条目状态生成菜单分块，并以真实标签估算自适应宽度与总高。
pub(crate) fn build_inline_video_menu_plan(
    active: bool,
    ready: bool,
    has_file_path: bool,
    has_source_url: bool,
    bytes: u64,
    viewport_w: f32,
) -> InlineVideoMenuPlan {
    let mut main = Vec::new();
    if active {
        main.push(row(
            InlineVideoMenuAction::Stop,
            crate::i18n::t("收起播放器").to_string(),
        ));
    }
    if ready {
        if has_file_path {
            main.push(row(
                InlineVideoMenuAction::Reveal,
                crate::i18n::t("定位本地视频文件").to_string(),
            ));
            main.push(row(
                InlineVideoMenuAction::OpenSystemPlayer,
                crate::i18n::t("用系统播放器打开").to_string(),
            ));
        }
        main.push(row(
            InlineVideoMenuAction::Redownload,
            crate::i18n::t("重新下载高清原片").to_string(),
        ));
    } else {
        main.push(row(
            InlineVideoMenuAction::Download,
            crate::i18n::t("离线下载").to_string(),
        ));
    }
    if has_source_url {
        main.push(row(
            InlineVideoMenuAction::CopyLink,
            crate::i18n::t("复制原视频链接").to_string(),
        ));
    }

    let mut blocks = vec![main];
    if ready {
        let label = if bytes > 0 {
            crate::i18n::tf(
                "删除本地视频仅留封面（{}）",
                &[("0", crate::video_intake::bytes_label(bytes))],
            )
        } else {
            crate::i18n::t("删除本地视频（仅保留封面）").to_string()
        };
        blocks.push(vec![row(InlineVideoMenuAction::Trim, label)]);
    }

    let content_width = blocks
        .iter()
        .flatten()
        .map(|entry| menu_item_content_width(&entry.label, None))
        .fold(0.0f32, f32::max);
    let width = fitted_menu_width(content_width, viewport_w);
    let block_heights: Vec<Vec<f32>> = blocks
        .iter()
        .map(|block| vec![m::ROW_H; block.len()])
        .collect();
    let height = menu_est_height(block_heights.iter().map(Vec::as_slice));
    InlineVideoMenuPlan {
        blocks,
        width,
        height,
    }
}

/// 当前打开的菜单若是 InlineVideo，则按与渲染相同的状态生成布局计划。
pub(crate) fn inline_video_menu_plan_for(
    menu: Option<&ContextMenu>,
    active_video: Option<&VideoKey>,
    viewport_w: f32,
) -> Option<InlineVideoMenuPlan> {
    let menu = menu?;
    let ContextMenuKind::InlineVideo {
        item_id,
        video_id,
        ready,
        file_path,
        source_url,
        bytes,
        ..
    } = &menu.kind
    else {
        return None;
    };
    let active = video_matches(active_video, item_id, video_id);
    Some(build_inline_video_menu_plan(
        active,
        *ready,
        file_path.is_some(),
        source_url.is_some(),
        *bytes,
        viewport_w,
    ))
}

/// 统一落位：InlineVideo 菜单以光标点为锚，夹紧进视口安全区并计算限高。
pub(crate) fn place_inline_video_menu(
    plan: &InlineVideoMenuPlan,
    pos: (f32, f32),
    viewport: (f32, f32),
) -> InlineVideoMenuPlacement {
    let view = crate::overlay_pos::Rect::new(0.0, 0.0, viewport.0, viewport.1);
    let placed = crate::overlay_pos::clamp_into(pos, (plan.width, plan.height), view);
    let max_h = placed
        .max_height
        .unwrap_or_else(|| crate::overlay_pos::height_from(view, placed.y).max(80.0));
    InlineVideoMenuPlacement {
        x: placed.x,
        y: placed.y,
        width: plan.width,
        height: plan.height.min(max_h),
        max_h,
    }
}

/// 原生 WebView 遮挡矩阵的 `context_menu` 位：播放中的 InlineVideo 菜单自身豁免，
/// 其它菜单仍按原逻辑整层隐藏。非播放态打开该菜单也不豁免，避免下载完成自动开播穿透。
pub(crate) fn context_menu_occludes_webview(
    menu: Option<&ContextMenu>,
    active_video: Option<&VideoKey>,
    mode_video: bool,
) -> bool {
    let Some(menu) = menu else {
        return false;
    };
    match &menu.kind {
        ContextMenuKind::InlineVideo {
            item_id, video_id, ..
        } if mode_video && video_matches(active_video, item_id, video_id) => false,
        _ => true,
    }
}

/// 原生 WebView 排除矩形：实测 bounds 优先（需有效且与视口有正面积交集），
/// 否则回退计划落位矩形；结果始终夹紧在视口内，越界/零尺寸不生成畸形洞。
pub(crate) fn inline_video_menu_exclude_rect(
    measured: Option<LogicalRect>,
    plan_placed: LogicalRect,
    viewport_w: f32,
    viewport_h: f32,
) -> LogicalRect {
    let clamp_to_view = |rect: LogicalRect| -> Option<LogicalRect> {
        if !(rect.x.is_finite()
            && rect.y.is_finite()
            && rect.w.is_finite()
            && rect.h.is_finite()
            && rect.w > 0.5
            && rect.h > 0.5
            && viewport_w.is_finite()
            && viewport_h.is_finite())
        {
            return None;
        }
        let left = rect.x.max(0.0);
        let top = rect.y.max(0.0);
        let right = (rect.x + rect.w).min(viewport_w);
        let bottom = (rect.y + rect.h).min(viewport_h);
        let clamped = LogicalRect::new(left, top, right - left, bottom - top);
        (clamped.w > 0.5 && clamped.h > 0.5).then_some(clamped)
    };
    measured
        .and_then(clamp_to_view)
        .or_else(|| clamp_to_view(plan_placed))
        .unwrap_or(plan_placed)
}

/// InlineVideo 菜单在原生层上必须裁掉的矩形；关闭 / 非该菜单时返回空（不残留）。
/// `measured` 为菜单根容器实测 bounds；首帧未就绪时回退到计划落位。
pub(crate) fn inline_video_menu_exclude_rects(
    menu: Option<&ContextMenu>,
    active_video: Option<&VideoKey>,
    measured: Option<LogicalRect>,
    viewport_w: f32,
    viewport_h: f32,
) -> Vec<LogicalRect> {
    let Some(menu) = menu else {
        return Vec::new();
    };
    let Some(plan) = inline_video_menu_plan_for(Some(menu), active_video, viewport_w) else {
        return Vec::new();
    };
    let pos = (menu.pos.x.as_f32(), menu.pos.y.as_f32());
    let placed = place_inline_video_menu(&plan, pos, (viewport_w, viewport_h));
    let plan_placed = LogicalRect::new(placed.x, placed.y, placed.width, placed.height);
    vec![inline_video_menu_exclude_rect(
        measured,
        plan_placed,
        viewport_w,
        viewport_h,
    )]
}

impl AppView {
    /// 原生 WebView 需裁掉的 InlineVideo 菜单真实矩形（关闭后自然为空）。
    pub(crate) fn inline_video_menu_exclude_rects(&self) -> Vec<LogicalRect> {
        let measured = self.video.inline_video_menu_bounds.get().map(|r| {
            LogicalRect::new(r.x, r.y, r.w, r.h)
        });
        inline_video_menu_exclude_rects(
            self.navigation.context_menu.as_ref(),
            self.video.active_video.as_ref(),
            measured,
            self.viewport_w,
            self.viewport_h,
        )
    }

    /// 菜单切换/关闭时清空实测 bounds，避免上一份菜单的旧矩形被下一帧误用。
    pub(crate) fn clear_inline_video_menu_bounds(&mut self) {
        self.video.inline_video_menu_bounds.set(None);
    }

    /// 动作语义明确要求停播时，停止当前匹配的原位播放（含灯箱收口）。
    pub(crate) fn stop_inline_video_for_action(
        &mut self,
        item_id: &ItemId,
        video_id: &str,
        cx: &mut Context<Self>,
    ) {
        let matches_active = self
            .video
            .active_video
            .as_ref()
            .is_some_and(|(aid, avid)| aid == item_id && avid.as_str() == video_id);
        if !matches_active {
            return;
        }
        if self.video.lightbox.is_some() {
            self.teardown_current_video_lightbox();
        }
        self.video.deactivate_video();
        self.refresh_video_ui(cx);
    }

    /// 渲染 InlineVideo 菜单内容：行文案/动作来自同源计划，宽度与排除矩形同源。
    pub(crate) fn build_inline_video_menu(
        &mut self,
        menu: &mut MenuPanel,
        plan: &InlineVideoMenuPlan,
        item_id: ItemId,
        video_id: String,
        file_path: Option<PathBuf>,
        source_url: Option<String>,
        bytes: u64,
        cx: &mut Context<Self>,
    ) {
        let p = self.palette;
        for block in &plan.blocks {
            menu.block();
            for entry in block {
                let action = entry.action;
                let stops_playback = action.stops_playback();
                let key = action.key();
                let mut item = menu_item(
                    key,
                    action.icon(),
                    entry.label.clone(),
                    None,
                    action.danger(),
                    &p,
                    self.hover_value(key),
                    cx,
                );
                item = match action {
                    InlineVideoMenuAction::Stop => {
                        let (id, vid) = (item_id.clone(), video_id.clone());
                        item.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.close_context_menu();
                            if stops_playback {
                                this.stop_inline_video_for_action(&id, &vid, cx);
                            }
                            cx.notify();
                        }))
                    }
                    InlineVideoMenuAction::Reveal => {
                        let Some(path) = file_path.clone() else {
                            continue;
                        };
                        item.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.close_context_menu();
                            this.bg.send(Job::RevealPath { path: path.clone() });
                            cx.notify();
                        }))
                    }
                    InlineVideoMenuAction::OpenSystemPlayer => {
                        let Some(path) = file_path.clone() else {
                            continue;
                        };
                        let (id, vid) = (item_id.clone(), video_id.clone());
                        item.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.close_context_menu();
                            if stops_playback {
                                this.stop_inline_video_for_action(&id, &vid, cx);
                            }
                            this.bg.send(Job::OpenPath(path.clone()));
                            cx.notify();
                        }))
                    }
                    InlineVideoMenuAction::Redownload => {
                        let (id, vid) = (item_id.clone(), video_id.clone());
                        item.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.close_context_menu();
                            if stops_playback {
                                this.stop_inline_video_for_action(&id, &vid, cx);
                            }
                            this.start_video_download_at(
                                id.clone(),
                                Some(vid.clone()),
                                true,
                                false,
                                cx,
                            );
                        }))
                    }
                    InlineVideoMenuAction::Download => {
                        let (id, vid) = (item_id.clone(), video_id.clone());
                        item.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.close_context_menu();
                            this.start_video_download_at(
                                id.clone(),
                                Some(vid.clone()),
                                false,
                                true,
                                cx,
                            );
                        }))
                    }
                    InlineVideoMenuAction::CopyLink => {
                        let Some(url) = source_url.clone() else {
                            continue;
                        };
                        item.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.close_context_menu();
                            cx.write_to_clipboard(ClipboardItem::new_string(url.clone()));
                            this.show_notice(crate::i18n::t("已复制原视频链接").into());
                            cx.notify();
                        }))
                    }
                    InlineVideoMenuAction::Trim => {
                        let (id, vid) = (item_id.clone(), video_id.clone());
                        let title = self.video_item_title(&item_id);
                        item.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.close_context_menu();
                            if stops_playback {
                                this.stop_inline_video_for_action(&id, &vid, cx);
                            }
                            this.open_direct_video_delete_confirm(
                                id.clone(),
                                Some(vid.clone()),
                                bytes,
                                Some(title.clone()),
                                window,
                                cx,
                            );
                        }))
                    }
                };
                menu.push(item, m::ROW_H);
            }
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/inline_video_menu_tests.rs"]
mod tests;
