//! 022 · 可复用空状态组件。
//!
//! 结构固定为「图示 + 标题 + 一句说明 + 最多一主一次按钮」：
//! - 图示由主题色派生的柔灰双色几何线框组成，不使用 emoji 或彩色插画；
//! - 大面板（Page）在可用区域内垂直居中偏上，卡片/行内嵌（Card / Row）更紧凑；
//! - 场景判定由纯函数 [`classify_empty_state`] 完成，便于单测覆盖与后续复用。
//!
//! 设计约束（来自 kubai-empty-states）：空状态只解释“为什么空”和“下一步做什么”，
//! 不写“暂无数据”，收件箱清空/回收站为空这类“已完成”场景不放按钮、不用强调色。

use crate::palette::{alpha_mul, mix, Palette};
use crate::ui::widgets::{
    icon_el, text_button, text_button_style, TextButtonKind,
};
use crate::{AppSpace, AppView, NavSel};
use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::ui::settings_modal::SettingsTab;

/// 组件尺寸：整页空状态 / 卡片内嵌 / 紧凑行内。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EmptyStateSize {
    Page,
    Card,
    Row,
}

/// 图示类型。全部用 GPUI 几何块或单色图标绘制，颜色取主题柔灰。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EmptyGlyph {
    /// 微缩卡片线框（首次空库）
    MiniCards,
    /// 打开的书本线稿（剪藏空库）
    BookOpen,
    /// 柔灰勾选（收件箱清空）
    Check,
    /// 回收站
    Trash,
    /// 搜索 / 筛选
    Search,
    /// 空文件夹
    Folder,
    /// 空标签
    Tag,
    /// 空归档
    Archive,
    /// 加载失败（双色告警）
    Warning,
    /// 兜底
    Sparkle,
}

/// 空状态场景。判定顺序见 [`classify_empty_state`]。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EmptyScene {
    /// 全库 0 条且无筛选：引导导入
    FirstRun,
    /// 收件箱已清空（库内仍有内容）
    InboxClear,
    /// 回收站为空
    TrashEmpty,
    /// 搜索 / 筛选无结果
    NoResults,
    /// 空文件夹
    EmptyFolder,
    /// 空标签
    EmptyTag,
    /// 空归档
    EmptyArchive,
    /// 加载 / 扫描失败
    LoadError,
    /// 其余视图（未读等）
    Generic,
}

/// 判定所需的最小上下文，纯数据、可在单测里直接构造。
pub struct EmptyContext<'a> {
    pub space: AppSpace,
    pub nav: &'a NavSel,
    /// 当前空间内全库条目数（未归档 + 归档 + 回收站）。
    pub total_in_space: usize,
    pub search_text: &'a str,
    /// 标签 / 颜色 / 扩展名筛选数量（不含搜索词）。
    pub filter_count: usize,
    pub load_error: Option<&'a str>,
}

/// 场景判定纯函数。
///
/// 优先顺序：错误态 → 搜索/筛选 → 回收站 → 文件夹 → 标签 → 归档 → 首次空库 →
/// 收件箱 → 兜底。首次空库只在对“全部/未读”等通用导航成立，
/// 避免在回收站里给出导入引导。
pub fn classify_empty_state(ctx: &EmptyContext<'_>) -> EmptyScene {
    if ctx.load_error.is_some() {
        return EmptyScene::LoadError;
    }
    if !ctx.search_text.trim().is_empty() || ctx.filter_count > 0 {
        return EmptyScene::NoResults;
    }
    match ctx.nav {
        NavSel::Trash => return EmptyScene::TrashEmpty,
        NavSel::Folder(_) => return EmptyScene::EmptyFolder,
        NavSel::Tag(_) => return EmptyScene::EmptyTag,
        NavSel::Archived => return EmptyScene::EmptyArchive,
        _ => {}
    }
    if ctx.total_in_space == 0 {
        return EmptyScene::FirstRun;
    }
    if matches!(ctx.nav, NavSel::Inbox) {
        return EmptyScene::InboxClear;
    }
    EmptyScene::Generic
}

/// 文案与图示规格；由场景 + 上下文派生，渲染层只负责摆放。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmptyStateSpec {
    pub scene: EmptyScene,
    pub size: EmptyStateSize,
    pub glyph: EmptyGlyph,
    pub title: String,
    pub description: String,
    pub primary: Option<&'static str>,
    pub secondary: Option<&'static str>,
    /// 主按钮是否为“导入本地图片”（仅图库首屏）。
    pub primary_imports: bool,
    /// 主按钮是否为“连接浏览器插件”（剪藏首屏：只收文章，不引导导入本地图片）。
    pub primary_connect: bool,
}

fn short_query(text: &str) -> String {
    let trimmed = text.trim();
    let mut chars = trimmed.chars();
    let head: String = chars.by_ref().take(18).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

impl EmptyStateSpec {
    pub fn for_context(scene: EmptyScene, size: EmptyStateSize, ctx: &EmptyContext<'_>) -> Self {
        let kind_label = if ctx.space == AppSpace::Clips {
            crate::i18n::t("剪藏")
        } else {
            crate::i18n::t("图片")
        };
        let (glyph, title, description, primary, secondary, primary_imports, primary_connect) = match scene {
            EmptyScene::FirstRun => {
                let clips = ctx.space == AppSpace::Clips;
                (
                    if clips {
                        EmptyGlyph::BookOpen
                    } else {
                        EmptyGlyph::MiniCards
                    },
                    crate::i18n::tf("还没有{kind_label}", &[("kind_label", format!("{}", kind_label))]),
                    if clips {
                        crate::i18n::t("连接浏览器插件，保存第一篇网页。").to_string()
                    } else {
                        crate::i18n::t("把图片拖进来，或导入本地文件夹，随时找回每一张素材。").to_string()
                    },
                    if clips {
                        Some(crate::i18n::t("连接浏览器插件"))
                    } else {
                        Some(crate::i18n::t("导入本地图片"))
                    },
                    if clips { None } else { Some(crate::i18n::t("连接浏览器插件")) },
                    !clips,
                    clips,
                )
            }
            EmptyScene::InboxClear => (
                EmptyGlyph::Check,
                crate::i18n::t("收件箱已全部清空").to_string(),
                if ctx.space == AppSpace::Clips {
                    crate::i18n::t("新剪藏的文章会先落在这里，处理完就回到干净状态。").to_string()
                } else {
                    crate::i18n::t("新导入的图片会先落在这里，处理完就回到干净状态。").to_string()
                },
                None,
                None,
                false,
                false,
            ),
            EmptyScene::TrashEmpty => (
                EmptyGlyph::Trash,
                crate::i18n::t("回收站是空的").to_string(),
                crate::i18n::t("移入回收站的图片会显示在这里。").to_string(),
                None,
                None,
                false,
                false,
            ),
            EmptyScene::NoResults => {
                let searched = !ctx.search_text.trim().is_empty();
                let title = if searched {
                    crate::i18n::tf("没有找到“{}”", &[("0", format!("{}", short_query(ctx.search_text)))])
                } else {
                    crate::i18n::t("没有符合筛选条件的内容").to_string()
                };
                let description = if searched && ctx.filter_count > 0 {
                    crate::i18n::t("换个关键词，或清空筛选后再看看。").to_string()
                } else if searched {
                    crate::i18n::t("换个关键词试试，或清空搜索回到全部内容。").to_string()
                } else {
                    crate::i18n::t("把筛选条件放宽一些，或清空筛选回到全部内容。").to_string()
                };
                (
                    EmptyGlyph::Search,
                    title,
                    description,
                    None,
                    Some(match (searched, ctx.filter_count > 0) {
                        (true, true) => crate::i18n::t("清空搜索和筛选"),
                        (true, false) => crate::i18n::t("清空搜索"),
                        _ => crate::i18n::t("清除筛选"),
                    }),
                    false,
                    false,
                )
            }
            EmptyScene::EmptyFolder => (
                EmptyGlyph::Folder,
                crate::i18n::t("这个文件夹还是空的").to_string(),
                crate::i18n::t("把素材拖到这里，或从其他位置移动进来。").to_string(),
                None,
                None,
                false,
                false,
            ),
            EmptyScene::EmptyTag => (
                EmptyGlyph::Tag,
                crate::i18n::t("还没有带这个标签的素材").to_string(),
                crate::i18n::t("在素材上添加这个标签后，就会出现在这里。").to_string(),
                None,
                None,
                false,
                false,
            ),
            EmptyScene::EmptyArchive => (
                EmptyGlyph::Archive,
                crate::i18n::t("归档里还没有内容").to_string(),
                crate::i18n::t("把暂时不用的素材归档，之后随时可以找回。").to_string(),
                None,
                None,
                false,
                false,
            ),
            EmptyScene::LoadError => (
                EmptyGlyph::Warning,
                crate::i18n::t("没能加载这个视图").to_string(),
                crate::i18n::t("你的文件没有丢失。确认储存库位置可访问后，重新加载即可。").to_string(),
                None,
                Some(crate::i18n::t("重新加载")),
                false,
                false,
            ),
            EmptyScene::Generic => (
                EmptyGlyph::Sparkle,
                crate::i18n::t("这里还没有内容").to_string(),
                crate::i18n::t("换一个位置看看，或导入新的素材。").to_string(),
                None,
                None,
                false,
                false,
            ),
        };
        Self {
            scene,
            size,
            glyph,
            title,
            description,
            primary,
            secondary,
            primary_imports,
            primary_connect,
        }
    }

    /// 首次空库整页展示；其余场景同样按整页处理（内容区为空时）。
    pub fn page(scene: EmptyScene, ctx: &EmptyContext<'_>) -> Self {
        Self::for_context(scene, EmptyStateSize::Page, ctx)
    }
}

// ---------- 图示 ----------

fn mini_cards_glyph(p: &Palette, scale: f32) -> Div {
    // 暗色下同一组柔灰需要更高一点的不透明度，否则线框会融进背景。
    let line = alpha_mul(p.text_tertiary, if p.is_dark { 0.34 } else { 0.16 });
    let back = alpha_mul(p.text_tertiary, if p.is_dark { 0.12 } else { 0.05 });
    let front_bg = if p.is_dark {
        mix(p.raised, p.text_tertiary, 0.08)
    } else {
        p.subtle
    };
    let tint = mix(front_bg, p.accent, if p.is_dark { 0.18 } else { 0.10 });
    div()
        .relative()
        .w(px(96. * scale))
        .h(px(64. * scale))
        .child(
            div()
                .absolute()
                .left(px(6. * scale))
                .top(px(4. * scale))
                .w(px(56. * scale))
                .h(px(42. * scale))
                .rounded(px(7. * scale))
                .bg(back)
                .border_1()
                .border_color(alpha_mul(line, 0.7)),
        )
        .child(
            div()
                .absolute()
                .right(px(4. * scale))
                .top(px(12. * scale))
                .w(px(54. * scale))
                .h(px(43. * scale))
                .rounded(px(7. * scale))
                .bg(back)
                .border_1()
                .border_color(alpha_mul(line, 0.85)),
        )
        .child(
            div()
                .absolute()
                .left(px(22. * scale))
                .top(px(17. * scale))
                .w(px(60. * scale))
                .h(px(45. * scale))
                .rounded(px(7. * scale))
                .bg(front_bg)
                .border_1()
                .border_color(line)
                .p(px(6. * scale))
                .child(
                    div()
                        .w_full()
                        .h(px(23. * scale))
                        .rounded(px(4. * scale))
                        .bg(tint),
                )
                .child(
                    div()
                        .mt(px(5. * scale))
                        .w(px(30. * scale))
                        .h(px(3. * scale))
                        .rounded(px(1.5))
                        .bg(alpha_mul(p.text_tertiary, 0.30)),
                )
                .child(
                    div()
                        .mt(px(3. * scale))
                        .w(px(20. * scale))
                        .h(px(3. * scale))
                        .rounded(px(1.5))
                        .bg(alpha_mul(p.text_tertiary, 0.18)),
                ),
        )
}

fn icon_glyph(name: IconName, p: &Palette, scale: f32, warning: bool) -> Div {
    let (bg, fg) = if warning {
        (
            alpha_mul(p.danger, 0.12),
            mix(p.danger, p.text_secondary, 0.25),
        )
    } else {
        (
            alpha_mul(p.text_tertiary, 0.08),
            alpha_mul(p.text_tertiary, 0.82),
        )
    };
    div()
        .relative()
        .w(px(44. * scale))
        .h(px(44. * scale))
        .rounded(px(14. * scale))
        .bg(bg)
        .border_1()
        .border_color(alpha_mul(p.text_tertiary, 0.10))
        .flex()
        .items_center()
        .justify_center()
        .child(icon_el(name, 19. * scale, fg))
        // 第二色：极淡的内圈，让图标块有“双色”层次而不噪。
        .child(
            div()
                .absolute()
                .w(px(30. * scale))
                .h(px(30. * scale))
                .rounded(px(10. * scale))
                .border_1()
                .border_color(alpha_mul(fg, 0.10)),
        )
}

fn glyph(spec: &EmptyStateSpec, p: &Palette) -> Div {
    let scale = match spec.size {
        EmptyStateSize::Page => 1.0,
        EmptyStateSize::Card => 0.74,
        EmptyStateSize::Row => 0.52,
    };
    match spec.glyph {
        EmptyGlyph::MiniCards => mini_cards_glyph(p, scale),
        EmptyGlyph::BookOpen => div()
            .flex()
            .items_center()
            .justify_center()
            .w(px(44. * scale))
            .h(px(44. * scale))
            .child(icon_el(
                IconName::BookOpen,
                29. * scale,
                alpha_mul(p.text_tertiary, 0.92),
            )),
        EmptyGlyph::Check => icon_glyph(IconName::CircleCheck, p, scale, false),
        EmptyGlyph::Trash => icon_glyph(IconName::Trash, p, scale, false),
        EmptyGlyph::Search => icon_glyph(IconName::Search, p, scale, false),
        EmptyGlyph::Folder => icon_glyph(IconName::Folder, p, scale, false),
        EmptyGlyph::Tag => icon_glyph(IconName::Tag, p, scale, false),
        EmptyGlyph::Archive => icon_glyph(IconName::Archive, p, scale, false),
        EmptyGlyph::Warning => icon_glyph(IconName::Info, p, scale, true),
        EmptyGlyph::Sparkle => icon_glyph(IconName::BookOpen, p, scale, false),
    }
}

// ---------- 按钮 ----------

fn primary_button(
    label: &'static str,
    spec: &EmptyStateSpec,
    p: &Palette,
    hover: f32,
    cx: &mut Context<AppView>,
) -> Stateful<Div> {
    let import = spec.primary_imports;
    let connect = spec.primary_connect;
    let (_, fg, _) = text_button_style(p, TextButtonKind::Primary, hover);
    text_button(p, "empty:primary", TextButtonKind::Primary, hover)
        .h(px(if spec.size == EmptyStateSize::Card {
            28.
        } else {
            32.
        }))
        .px(px(14.))
        .cursor_pointer()
        .when(!connect, |d| {
            d.child(icon_el(
                if import {
                    IconName::Plus
                } else {
                    IconName::Inbox
                },
                13.,
                fg,
            ))
        })
        .child(label)
        .on_hover(cx.listener(|this, h: &bool, _, cx| {
            this.set_hover_target("empty:primary", if *h { 1. } else { 0. });
            cx.notify();
        }))
        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
            if connect {
                if label == crate::i18n::t("试试剪藏网页") || label == crate::i18n::t("重看教程") {
                    this.open_extension_guide(true);
                    this.grid_focus.focus(window, cx);
                } else {
                    this.open_settings(SettingsTab::Extension, cx);
                }
                cx.notify();
            } else if import {
                let target = this.current_folder_id();
                cx.spawn(async move |this, cx| {
                    let picked: Vec<std::path::PathBuf> = crate::pick::images().await;
                    if !picked.is_empty() {
                        let _ = this.update(cx, |this, cx| {
                            this.start_import_into(
                                vec![crate::api::ImportSource::Paths(picked)],
                                target,
                            );
                            cx.notify();
                        });
                    }
                })
                .detach();
            } else {
                this.set_nav(crate::NavSel::All, window, cx);
            }
        }))
}

fn secondary_button(
    label: &'static str,
    scene: EmptyScene,
    spec: &EmptyStateSpec,
    p: &Palette,
    hover: f32,
    cx: &mut Context<AppView>,
) -> Stateful<Div> {
    text_button(p, "empty:secondary", TextButtonKind::Secondary, hover)
        .h(px(if spec.size == EmptyStateSize::Card {
            28.
        } else {
            32.
        }))
        .px(px(13.))
        .cursor_pointer()
        .child(label)
        .on_hover(cx.listener(|this, h: &bool, _, cx| {
            this.set_hover_target("empty:secondary", if *h { 1. } else { 0. });
            cx.notify();
        }))
        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| match scene {
            EmptyScene::FirstRun => {
                this.open_settings(SettingsTab::Extension, cx);
            }
            EmptyScene::NoResults => {
                this.clear_all_filters(window, cx);
            }
            EmptyScene::LoadError => {
                this.presentation.load_error = None;
                this.refresh_stats();
                this.request_query(true);
                cx.notify();
            }
            _ => {}
        }))
}

/// 渲染整页空状态。调用方保证当前列表确实为空。
pub fn render_empty_state(
    p: &Palette,
    spec: &EmptyStateSpec,
    hover: (f32, f32),
    cx: &mut Context<AppView>,
) -> Div {
    let (title_size, desc_size, glyph_gap, btn_gap) = match spec.size {
        EmptyStateSize::Page => (15.0, 12.5, 14.0, 14.0),
        EmptyStateSize::Card => (13.0, 11.5, 10.0, 10.0),
        EmptyStateSize::Row => (12.5, 11.5, 8.0, 8.0),
    };

    let mut text = v_flex()
        .items_center()
        .gap(px(5.))
        .min_w(px(0.))
        .max_w(px(360.))
        .child(
            div()
                .text_size(px(title_size))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if spec.scene == EmptyScene::FirstRun {
                    p.text
                } else {
                    p.text_secondary
                })
                .child(spec.title.clone()),
        )
        .child(
            div()
                .text_size(px(desc_size))
                .line_height(relative(1.45))
                .text_color(p.text_tertiary)
                .text_center()
                .child(spec.description.clone()),
        );

    let mut actions = h_flex().gap(px(6.)).flex_wrap().justify_center();
    if spec.primary.is_some() || spec.secondary.is_some() {
        if let Some(label) = spec.primary {
            actions = actions.child(primary_button(label, spec, p, hover.0, cx));
        }
        if let Some(label) = spec.secondary {
            actions = actions.child(secondary_button(label, spec.scene, spec, p, hover.1, cx));
        }
    }
    let has_actions = spec.primary.is_some() || spec.secondary.is_some();
    if has_actions {
        text = text.child(div().h(px(btn_gap)));
        text = text.child(actions);
    }

    // 大面板：垂直居中后整体上移约 6%，落在视觉 40% 附近。
    let lift = match spec.size {
        EmptyStateSize::Page => 44.0,
        EmptyStateSize::Card => 6.0,
        EmptyStateSize::Row => 0.0,
    };
    let inner = match spec.size {
        EmptyStateSize::Row => h_flex()
            .items_center()
            .gap(px(10.))
            .child(glyph(spec, p))
            .child(text),
        _ => v_flex()
            .items_center()
            .gap(px(glyph_gap))
            .child(glyph(spec, p))
            .child(text),
    };

    div()
        .absolute()
        .inset_0()
        .px(px(20.))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .child(div().relative().top(px(-lift)).child(inner))
}

#[cfg(test)]
mod tests {
    // 父模块 `use gpui_kit::*` 会引入 gpui 的 `test` 宏，测试模块改用显式导入。
    use super::{classify_empty_state, EmptyContext, EmptyGlyph, EmptyScene, EmptyStateSpec};
    use crate::{AppSpace, NavSel};

    fn ctx<'a>(
        nav: &'a NavSel,
        total: usize,
        search: &'a str,
        filters: usize,
        error: Option<&'a str>,
    ) -> EmptyContext<'a> {
        EmptyContext {
            space: AppSpace::Gallery,
            nav,
            total_in_space: total,
            search_text: search,
            filter_count: filters,
            load_error: error,
        }
    }

    #[test]
    fn load_error_wins_over_everything() {
        let c = ctx(&NavSel::Inbox, 12, "cat", 2, Some("io error"));
        assert_eq!(classify_empty_state(&c), EmptyScene::LoadError);
    }

    #[test]
    fn filters_and_search_are_no_results() {
        let c = ctx(&NavSel::Inbox, 12, "", 1, None);
        assert_eq!(classify_empty_state(&c), EmptyScene::NoResults);
        let c = ctx(&NavSel::All, 12, "  云海  ", 0, None);
        assert_eq!(classify_empty_state(&c), EmptyScene::NoResults);
    }

    #[test]
    fn first_run_needs_empty_library_and_no_filters() {
        let c = ctx(&NavSel::All, 0, "", 0, None);
        assert_eq!(classify_empty_state(&c), EmptyScene::FirstRun);
        let c = ctx(&NavSel::Inbox, 0, "", 0, None);
        assert_eq!(classify_empty_state(&c), EmptyScene::FirstRun);
    }

    #[test]
    fn inbox_clear_only_when_library_has_content() {
        let c = ctx(&NavSel::Inbox, 9, "", 0, None);
        assert_eq!(classify_empty_state(&c), EmptyScene::InboxClear);
    }

    #[test]
    fn inbox_clear_copy_matches_space() {
        // 剪藏页不再写「新截图和拖进来的内容」；剪藏与图像各说各的收件内容。
        let clips = EmptyContext {
            space: AppSpace::Clips,
            nav: &NavSel::Inbox,
            total_in_space: 9,
            search_text: "",
            filter_count: 0,
            load_error: None,
        };
        let spec = EmptyStateSpec::page(classify_empty_state(&clips), &clips);
        assert!(spec.description.contains("剪藏的文章"), "{}", spec.description);
        assert!(!spec.description.contains("截图"), "{}", spec.description);
        let gallery = ctx(&NavSel::Inbox, 9, "", 0, None);
        let spec = EmptyStateSpec::page(classify_empty_state(&gallery), &gallery);
        assert!(spec.description.contains("导入的图片"), "{}", spec.description);
        assert!(!spec.description.contains("截图"), "{}", spec.description);
    }

    #[test]
    fn trash_empty_is_scoped_to_trash() {
        let c = ctx(&NavSel::Trash, 9, "", 0, None);
        assert_eq!(classify_empty_state(&c), EmptyScene::TrashEmpty);
        let c = ctx(&NavSel::Trash, 0, "", 0, None);
        assert_eq!(classify_empty_state(&c), EmptyScene::TrashEmpty);
    }

    #[test]
    fn folder_tag_archive_get_their_own_scenes() {
        let folder = NavSel::Folder("f1".into());
        let tag = NavSel::Tag("灵感".into());
        assert_eq!(
            classify_empty_state(&ctx(&folder, 10, "", 0, None)),
            EmptyScene::EmptyFolder
        );
        assert_eq!(
            classify_empty_state(&ctx(&tag, 10, "", 0, None)),
            EmptyScene::EmptyTag
        );
        assert_eq!(
            classify_empty_state(&ctx(&NavSel::Archived, 10, "", 0, None)),
            EmptyScene::EmptyArchive
        );
    }

    #[test]
    fn generic_nav_falls_back() {
        let c = ctx(&NavSel::Unread, 10, "", 0, None);
        assert_eq!(classify_empty_state(&c), EmptyScene::Generic);
    }

    #[test]
    fn first_run_has_primary_and_secondary() {
        let c = ctx(&NavSel::All, 0, "", 0, None);
        let scene = classify_empty_state(&c);
        let spec = EmptyStateSpec::page(scene, &c);
        assert_eq!(spec.primary, Some("导入本地图片"));
        assert_eq!(spec.secondary, Some("连接浏览器插件"));
        assert!(spec.primary_imports);
        assert!(!spec.primary_connect);
    }

    #[test]
    fn clips_first_run_uses_connect_as_primary() {
        let c = EmptyContext {
            space: AppSpace::Clips,
            nav: &NavSel::All,
            total_in_space: 0,
            search_text: "",
            filter_count: 0,
            load_error: None,
        };
        let spec = EmptyStateSpec::page(classify_empty_state(&c), &c);
        assert_eq!(spec.primary, Some("连接浏览器插件"));
        assert!(spec.primary_connect);
        assert!(!spec.primary_imports);
        assert!(spec.secondary.is_none());
        assert!(!spec.description.contains("导入本地图片"));
        // 场景 58：book-open 线稿 + 「还没有剪藏」+ 「连接浏览器插件，保存第一篇网页。」
        assert_eq!(spec.glyph, EmptyGlyph::BookOpen);
        assert_eq!(spec.title, "还没有剪藏");
        assert_eq!(spec.description, "连接浏览器插件，保存第一篇网页。");
    }

    #[test]
    fn inbox_and_trash_have_no_buttons() {
        let c = ctx(&NavSel::Inbox, 5, "", 0, None);
        let spec = EmptyStateSpec::page(classify_empty_state(&c), &c);
        assert!(spec.primary.is_none() && spec.secondary.is_none());
        let c = ctx(&NavSel::Trash, 5, "", 0, None);
        let spec = EmptyStateSpec::page(classify_empty_state(&c), &c);
        assert!(spec.primary.is_none() && spec.secondary.is_none());
    }

    #[test]
    fn no_results_mentions_search_term_and_offers_clear() {
        let c = ctx(&NavSel::All, 8, "海边 日落", 1, None);
        let spec = EmptyStateSpec::page(classify_empty_state(&c), &c);
        assert!(spec.title.contains("海边 日落"));
        assert_eq!(spec.secondary, Some("清空搜索和筛选"));
        assert!(spec.primary.is_none());
    }

    #[test]
    fn no_placeholder_language_like_temporarily_no_data() {
        for scene in [
            EmptyScene::FirstRun,
            EmptyScene::InboxClear,
            EmptyScene::TrashEmpty,
            EmptyScene::NoResults,
            EmptyScene::EmptyFolder,
            EmptyScene::EmptyTag,
            EmptyScene::EmptyArchive,
            EmptyScene::LoadError,
            EmptyScene::Generic,
        ] {
            let c = ctx(&NavSel::All, 0, "", 0, None);
            let spec = EmptyStateSpec::page(scene, &c);
            assert!(!spec.title.contains("暂无数据"));
            assert!(!spec.description.contains("暂无数据"));
        }
    }
}
