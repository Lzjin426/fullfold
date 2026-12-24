//! 阅读器顶栏自适应布局：在最小面板宽度（信息栏展开 300px / 常规 360px）下
//! 由宽到窄逐档压缩间距、按钮尺寸、标注文字胶囊与分段标签，保证关键按钮不被
//! `overflow_hidden` 裁切；同时为悬停气泡 / 归档确认提供与真实槽位同源的右缘偏移。

use super::*;

use crate::ui::metrics::{SPACE_2, SPACE_4};

/// 阅读器顶栏高度：顶栏永远全宽通栏、原地不动，右侧标注面板/抽屉一律从这条底线以下开始。
pub(crate) const READER_HEADER_H: f32 = 52.0;
/// 顶栏左右基础内边距与间距档位。
pub(crate) const HEADER_PAD_NORMAL: f32 = 14.0;
pub(crate) const HEADER_PAD_COMPACT: f32 = 8.0;
pub(crate) const HEADER_PAD_DENSE: f32 = 6.0;
pub(crate) const HEADER_GAP_NORMAL: f32 = SPACE_4;
pub(crate) const HEADER_GAP_COMPACT: f32 = SPACE_2;
pub(crate) const HEADER_BTN_NORMAL: f32 = 30.0;
pub(crate) const HEADER_BTN_COMPACT: f32 = 28.0;
pub(crate) const HEADER_BTN_DENSE: f32 = 26.0;
pub(crate) const HEADER_BTN_SMALL: f32 = 22.0;
/// 更新圆徽探针命中宽度（与 `update_badge::BADGE_HIT` 同步）。
pub(crate) const HEADER_UPDATE_BADGE_W: f32 = 28.0;
/// 分段切换的图标标签宽度（常规 / 极窄档）。
pub(crate) const VIEW_TOGGLE_ICON_TAB_W: f32 = 24.0;
pub(crate) const VIEW_TOGGLE_ICON_SMALL_TAB_W: f32 = 20.0;

/// 顶栏「标注 (N)」入口形态：宽裕时文字胶囊，窄窗压缩为纯图标按钮。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AnnotationToggleMode {
    Text,
    Icon,
}

/// 「纯净阅读 | 网页快照」分段控件形态：完整文字 → 紧凑文字 → 纯图标 → 极窄图标 → 隐藏。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ViewToggleMode {
    Full,
    CompactText,
    Icon,
    IconSmall,
    Hidden,
}

/// 顶栏布局计划（渲染与悬停气泡槽位计算共用同一份几何）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ReaderHeaderPlan {
    /// 左内边距（含 macOS 专注态交通灯避让后的有效值）。
    pub pad_l: f32,
    /// 右内边距基础值（不含窗口控制区避让）。
    pub pad_r_base: f32,
    pub gap: f32,
    pub btn_w: f32,
    pub annotation_mode: AnnotationToggleMode,
    /// 文字胶囊估算宽度（Icon 形态时等于 `btn_w`）。
    pub annotation_w: f32,
    /// 翻译激活胶囊宽度（0 表示纯图标形态，沿用 `btn_w`）。
    pub translate_w: f32,
    pub view_toggle: ViewToggleMode,
    /// 分段控件整体宽度（Hidden 时为 0）。
    pub view_toggle_w: f32,
    /// 是否渲染「30 天版本历史」文字按钮。
    pub show_history: bool,
    /// 「30 天版本历史」按钮槽宽（`show_history=false` 时为 0）。
    pub history_w: f32,
    pub show_update_badge: bool,
    /// 顶栏全部固定元素 + 内边距 + 间距的总宽度（不含弹性空白，理论值）。
    pub total_w: f32,
}

/// 顶栏右侧工具按钮的窗口逻辑矩形（渲染槽位与回归测试共用同一份计划几何）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct HeaderToolRect<'a> {
    pub key: &'a str,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl ReaderHeaderPlan {
    /// 某个顶栏工具的占位宽度（与真实渲染同源）。
    pub(crate) fn slot_width(&self, key: &str) -> f32 {
        if key == "rp:history" {
            if self.show_history { self.history_w } else { 0.0 }
        } else if key == "rp:annotations" && self.annotation_mode == AnnotationToggleMode::Text {
            self.annotation_w
        } else if key == "rp:translate" && self.translate_w > 0.0 {
            self.translate_w
        } else {
            self.btn_w
        }
    }

    /// 目标工具按钮右缘到阅读面板右缘的距离，用作悬停气泡 / 归档确认的 `right` 锚点。
    pub(crate) fn tooltip_offset(&self, tools: &[&str], target: &str, controls_avoid: f32) -> f32 {
        let mut offset = self.pad_r_base + controls_avoid.max(0.0);
        if self.show_update_badge {
            offset += HEADER_UPDATE_BADGE_W + self.gap;
        }
        let mut after_target = false;
        for key in tools {
            let width = self.slot_width(key);
            if width <= 0.0 {
                continue;
            }
            if after_target {
                offset += width + self.gap;
            }
            if *key == target {
                after_target = true;
            }
        }
        offset
    }

    /// 右侧工具按钮（不含更新圆徽）在窗口内的真实槽位矩形；与 `tooltip_offset` 同源。
    pub(crate) fn right_cluster_rects<'a>(
        &self,
        pane_w: f32,
        tools: &'a [&'a str],
        controls_avoid: f32,
    ) -> Vec<HeaderToolRect<'a>> {
        let mut right = pane_w - self.pad_r_base - controls_avoid.max(0.0);
        if self.show_update_badge {
            right -= HEADER_UPDATE_BADGE_W + self.gap;
        }
        let h = crate::ui::metrics::TOOLBAR_PILL_BTN_H;
        let y = (READER_HEADER_H - h) * 0.5;
        let mut out: Vec<HeaderToolRect<'a>> = Vec::with_capacity(tools.len());
        for key in tools.iter().rev() {
            let w = self.slot_width(key);
            if w <= 0.0 {
                continue;
            }
            right -= w;
            out.push(HeaderToolRect { key: *key, x: right, y, w, h });
            right -= self.gap;
        }
        out.reverse();
        out
    }
}

/// 顶栏排版的输入：全部来自当前渲染上下文（纯数据，便于单测）。
pub(crate) struct ReaderHeaderInput<'a> {
    pub pane_w: f32,
    /// macOS 专注阅读时左侧需让出交通灯安全区。
    pub focus_mac: bool,
    /// 右侧窗口控制区需要避让的宽度。
    pub controls_avoid: f32,
    /// 当前实际渲染的右侧工具（从左到右）。
    pub tools: &'a [&'a str],
    /// 当前语言下的「标注 (N)」胶囊文案。
    pub annotations_label: &'a str,
    /// 翻译按钮激活胶囊文案（`None` 为纯图标形态）。
    pub translate_label: Option<&'a str>,
    /// 当前语言下的纯净阅读 / 网页快照分段标签。
    pub clean_label: &'a str,
    pub snapshot_label: &'a str,
    /// 是否渲染「纯净阅读 | 网页快照」分段控件。
    pub show_view_toggle: bool,
    /// 「30 天版本历史」按钮文案（`None` 表示当前不可用/非文章，不参与布局）。
    pub history_label: Option<&'a str>,
    /// 侧栏收起 / 专注模式时是否可能渲染更新圆徽。
    pub has_update_badge: bool,
}

/// 阅读器顶栏 + 右侧标注面板的统一布局输入（全部来自当前渲染上下文纯数据）。
pub(crate) struct ReaderChromeInput<'a> {
    pub header: ReaderHeaderInput<'a>,
    pub annotations_open: bool,
    pub reader_show_annotations: bool,
    pub clean_article: bool,
    pub find_open: bool,
    pub typography_open: bool,
    pub reader_max_w: f32,
    pub side_pad: f32,
    pub viewport_h: f32,
}

impl<'a> ReaderChromeInput<'a> {
    /// 从真实阅读器状态构造统一布局输入（生产渲染与回归测试共用同一入口）。
    pub(crate) fn from_reader_state(
        header: ReaderHeaderInput<'a>,
        clip: Option<&ClipReaderState>,
        reader_show_annotations: bool,
        reader_max_w: f32,
        viewport_h: f32,
    ) -> Self {
        // 0 条标注与 N 条标注同走宽屏透明留白面板，不再把「无标注」判成窄窗抽屉。
        let clean_article = clip.is_some_and(|c| {
            c.view_mode == ReaderViewMode::Clean
                && c.item
                    .as_ref()
                    .is_some_and(|item| item.kind == ItemKind::Article)
        });
        let pane_w = header.pane_w;
        Self {
            header,
            annotations_open: clip.is_some_and(|c| c.annotations_open),
            reader_show_annotations,
            clean_article,
            find_open: clip.is_some_and(|c| c.find.open),
            typography_open: clip.is_some_and(|c| c.typography_open),
            reader_max_w,
            side_pad: super::reader_side_pad(pane_w),
            viewport_h,
        }
    }
}

/// 宽屏右侧标注面板计划（仅随文边注面板形态出现）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct MarginPanelPlan {
    pub geometry: super::annotations::layout::MarginPanelGeometry,
}

/// 阅读器顶栏 + 面板形态的统一结果：pane 渲染与回归测试共用同一生产入口。
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ReaderChromePlan<'a> {
    pub header: ReaderHeaderPlan,
    pub right_tools: Vec<HeaderToolRect<'a>>,
    pub margin_panel: Option<MarginPanelPlan>,
    pub margin_notes_visible: bool,
}

/// 一次算清顶栏计划、右侧按钮真实矩形与宽屏标注面板形态/几何。
/// 顶栏只消费 `header`；标注面板是否出现由 `annotations_open` 与宽窄 fit 决定，绝不回写顶栏。
pub(crate) fn plan_reader_chrome<'a>(input: &ReaderChromeInput<'a>) -> ReaderChromePlan<'a> {
    let header = plan_reader_header(&input.header);
    let right_tools = header.right_cluster_rects(
        input.header.pane_w,
        input.header.tools,
        input.header.controls_avoid,
    );
    let margin_notes_visible = input.reader_show_annotations
        && input.clean_article
        && input.annotations_open
        && super::annotations::layout::margin_notes_fit(
            input.header.pane_w,
            input.reader_max_w,
            input.side_pad,
        );
    let margin_panel = if super::annotations::layout::margin_layer_should_render(
        margin_notes_visible,
        input.find_open,
        input.typography_open,
    ) {
        let geometry =
            super::annotations::layout::margin_panel_geometry(input.header.pane_w, input.viewport_h);
        (geometry.rect.h > 0.5 && geometry.rect.w > 0.5).then_some(MarginPanelPlan { geometry })
    } else {
        None
    };
    ReaderChromePlan {
        header,
        right_tools,
        margin_panel,
        margin_notes_visible,
    }
}

struct Tier {
    pad: f32,
    gap: f32,
    btn_w: f32,
    annotation: AnnotationToggleMode,
    toggle: ViewToggleMode,
}

pub(crate) fn text_width_px(text: &str, font_px: f32) -> f32 {
    text.chars()
        .map(|c| if c.is_ascii() { font_px * 0.56 } else { font_px })
        .sum::<f32>()
        .ceil()
}

/// 胶囊文案共享测量入口：标注胶囊与译文胶囊同源，禁止业务页各自猜字宽。
pub(crate) fn pill_text_width(label: &str, font_px: f32) -> f32 {
    text_width_px(label, font_px)
}

/// 顶栏标注文字胶囊宽度：左右内边距 9×2 + 图标 14 + 间距 5 + 本地化文案估算。
pub(crate) fn annotation_pill_width(label: &str) -> f32 {
    2.0 * 9.0 + 14.0 + 5.0 + pill_text_width(label, 12.0)
}

/// 分段切换控件宽度：外槽左右 2px 内边距 + 1px 边框 + 2px 段间距 = 8；
/// 文字档按两段等宽（取较长标签）估算，图标档按固定标签宽度。
pub(crate) fn view_toggle_width(
    mode: ViewToggleMode,
    clean_label: &str,
    snapshot_label: &str,
) -> f32 {
    match mode {
        ViewToggleMode::Full => {
            let tab = text_width_px(clean_label, 12.0)
                .max(text_width_px(snapshot_label, 12.0))
                + 2.0 * 10.0;
            8.0 + 2.0 * tab
        }
        ViewToggleMode::CompactText => {
            let tab = text_width_px(clean_label, 11.0)
                .max(text_width_px(snapshot_label, 11.0))
                + 2.0 * 4.0;
            8.0 + 2.0 * tab
        }
        ViewToggleMode::Icon => 8.0 + 2.0 * VIEW_TOGGLE_ICON_TAB_W,
        ViewToggleMode::IconSmall => 8.0 + 2.0 * VIEW_TOGGLE_ICON_SMALL_TAB_W,
        ViewToggleMode::Hidden => 0.0,
    }
}

/// 「30 天版本历史」文字按钮槽宽：左右内边距 7×2 + clock 图标 13 + 间距 4 + 文案实测宽。
pub(crate) fn reader_history_btn_width(label: &str) -> f32 {
    2.0 * 7.0 + 13.0 + 4.0 + pill_text_width(label, 11.5)
}

fn candidate_total(
    input: &ReaderHeaderInput<'_>,
    tier: &Tier,
    annotation_w: f32,
    toggle: ViewToggleMode,
    show_badge: bool,
    show_history: bool,
) -> f32 {
    let toggle_shown = input.show_view_toggle && toggle != ViewToggleMode::Hidden;
    let history_w = input
        .history_label
        .filter(|_| show_history)
        .map(reader_history_btn_width)
        .unwrap_or(0.0);
    let tool_w = |key: &str| {
        if key == "rp:history" {
            history_w
        } else if key == "rp:annotations" && tier.annotation == AnnotationToggleMode::Text {
            annotation_w
        } else if key == "rp:translate" {
            input
                .translate_label
                .map(super::translation::translate_pill_width)
                .unwrap_or(tier.btn_w)
        } else {
            tier.btn_w
        }
    };
    let tools_w: f32 = input
        .tools
        .iter()
        .filter(|key| **key != "rp:history" || history_w > 0.0)
        .map(|key| tool_w(key))
        .sum();
    let toggle_w = if toggle_shown {
        view_toggle_width(toggle, input.clean_label, input.snapshot_label)
    } else {
        0.0
    };
    let badge_w = if show_badge { HEADER_UPDATE_BADGE_W } else { 0.0 };
    let widths = tier.btn_w + toggle_w + tools_w + badge_w;
    let included_tools = input
        .tools
        .iter()
        .filter(|key| **key != "rp:history" || history_w > 0.0)
        .count();
    let children = 1 // 专注按钮
        + usize::from(toggle_shown)
        + 1 // 中间拖窗弹性区
        + included_tools
        + usize::from(show_badge);
    let gaps = children.saturating_sub(1) as f32 * tier.gap;
    let pad_l = if input.focus_mac {
        crate::MAC_TRAFFIC_LIGHT_SAFE_W
    } else {
        tier.pad
    };
    pad_l + tier.pad + input.controls_avoid.max(0.0) + widths + gaps
}

/// 计算当前面板宽度下的顶栏档位：先保文字与更新圆徽，再逐档压缩间距/按钮/分段标签，
/// 极端情况下才隐藏更新圆徽或分段控件；右侧关键按钮始终排在最前不被裁切。
pub(crate) fn plan_reader_header(input: &ReaderHeaderInput<'_>) -> ReaderHeaderPlan {
    const TIERS: [Tier; 5] = [
        Tier {
            pad: HEADER_PAD_NORMAL,
            gap: HEADER_GAP_NORMAL,
            btn_w: HEADER_BTN_NORMAL,
            annotation: AnnotationToggleMode::Text,
            toggle: ViewToggleMode::Full,
        },
        Tier {
            pad: HEADER_PAD_COMPACT,
            gap: HEADER_GAP_COMPACT,
            btn_w: HEADER_BTN_COMPACT,
            annotation: AnnotationToggleMode::Icon,
            toggle: ViewToggleMode::CompactText,
        },
        Tier {
            pad: HEADER_PAD_COMPACT,
            gap: HEADER_GAP_COMPACT,
            btn_w: HEADER_BTN_DENSE,
            annotation: AnnotationToggleMode::Icon,
            toggle: ViewToggleMode::Icon,
        },
        Tier {
            pad: HEADER_PAD_DENSE,
            gap: HEADER_GAP_COMPACT,
            btn_w: HEADER_BTN_SMALL,
            annotation: AnnotationToggleMode::Icon,
            toggle: ViewToggleMode::IconSmall,
        },
        Tier {
            pad: HEADER_PAD_DENSE,
            gap: 2.0,
            btn_w: HEADER_BTN_SMALL,
            annotation: AnnotationToggleMode::Icon,
            toggle: ViewToggleMode::IconSmall,
        },
    ];
    let pill_w = annotation_pill_width(input.annotations_label);
    let history_w = input
        .history_label
        .map(reader_history_btn_width)
        .unwrap_or(0.0);
    let badge_attempts: &[bool] = if input.has_update_badge {
        &[true, false]
    } else {
        &[false]
    };
    let history_attempts: &[bool] = if input.history_label.is_some() {
        &[true, false]
    } else {
        &[false]
    };
    let mut chosen: Option<ReaderHeaderPlan> = None;
    let mut fallback: Option<ReaderHeaderPlan> = None;
    'search: for &show_history in history_attempts {
        for hide_toggle in [false, true] {
            for &show_badge in badge_attempts {
                for tier in &TIERS {
                    let toggle = if hide_toggle || !input.show_view_toggle {
                        ViewToggleMode::Hidden
                    } else {
                        tier.toggle
                    };
                    let total_w =
                        candidate_total(input, tier, pill_w, toggle, show_badge, show_history);
                    let effective_toggle = if input.show_view_toggle {
                        toggle
                    } else {
                        ViewToggleMode::Hidden
                    };
                    let toggle_w = if effective_toggle == ViewToggleMode::Hidden {
                        0.0
                    } else {
                        view_toggle_width(effective_toggle, input.clean_label, input.snapshot_label)
                    };
                    let plan = ReaderHeaderPlan {
                        pad_l: if input.focus_mac {
                            crate::MAC_TRAFFIC_LIGHT_SAFE_W
                        } else {
                            tier.pad
                        },
                        pad_r_base: tier.pad,
                        gap: tier.gap,
                        btn_w: tier.btn_w,
                        annotation_mode: tier.annotation,
                        annotation_w: if tier.annotation == AnnotationToggleMode::Text {
                            pill_w
                        } else {
                            tier.btn_w
                        },
                        translate_w: input
                            .translate_label
                            .map(super::translation::translate_pill_width)
                            .unwrap_or(0.0),
                        view_toggle: effective_toggle,
                        view_toggle_w: toggle_w,
                        show_history,
                        history_w: if show_history { history_w } else { 0.0 },
                        show_update_badge: show_badge,
                        total_w,
                    };
                    if total_w <= input.pane_w + 0.01 {
                        chosen = Some(plan);
                        break 'search;
                    }
                    fallback = Some(plan);
                }
            }
        }
    }
    chosen.or(fallback).unwrap_or(ReaderHeaderPlan {
        pad_l: HEADER_PAD_DENSE,
        pad_r_base: HEADER_PAD_DENSE,
        gap: HEADER_GAP_COMPACT,
        btn_w: HEADER_BTN_SMALL,
        annotation_mode: AnnotationToggleMode::Icon,
        annotation_w: HEADER_BTN_SMALL,
        translate_w: 0.0,
        view_toggle: ViewToggleMode::Hidden,
        view_toggle_w: 0.0,
        show_history: false,
        history_w: 0.0,
        show_update_badge: false,
        total_w: 0.0,
    })
}

/// 顶栏各工具按钮的悬停提示文案（由当前语言与快捷键动态生成）。
pub(crate) struct ReaderToolTips<'a> {
    pub focus: &'a str,
    pub find: &'a str,
    pub typo: &'a str,
    pub translate: &'a str,
    pub annotations: &'a str,
    pub archive: &'a str,
    pub inspector: &'a str,
    pub more: &'a str,
    pub history: &'a str,
}
