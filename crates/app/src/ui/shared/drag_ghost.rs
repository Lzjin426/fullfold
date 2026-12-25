//! Drag payloads and their visual ghosts.

use crate::ui::compare_window::{DragOutPayload, DragOutState, pointer_outside_viewport};
use crate::*;

// ---------- 拖拽载荷与幽灵视图 ----------

/// 库内素材拖拽载荷：单选或多选整组拖到侧栏文件夹 / 标签 / 回收站。
#[derive(Clone)]
pub(crate) struct DragItems {
    pub ids: Vec<ItemId>,
}

/// 外部仓库图库拖拽的单张图片描述（拖出窗外打开独立对照窗用）。
#[derive(Clone, Debug)]
pub(crate) struct QuietDragItem {
    pub abs: PathBuf,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub is_video: bool,
}

/// 外部仓库图库拖拽载荷：独立类型，绝不被侧栏文件夹/标签的 `DragItems` 投递目标误收。
#[derive(Clone)]
pub(crate) struct DragQuietImages {
    pub items: Vec<QuietDragItem>,
}

/// 侧栏文件夹拖拽载荷：调整父子层级。
#[derive(Clone)]
pub(crate) struct DragFolder {
    pub id: FolderId,
    pub name: String,
}

pub(crate) struct DragGhost {
    pub label: String,
    pub icon: IconName,
    pub accent: Hsla,
    /// 预览原点锚定在源元素原点；文字幽灵用按压偏移把它挪到光标旁。
    pub pad: Point<Pixels>,
}

impl Render for DragGhost {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.body()
    }
}

impl DragGhost {
    fn body(&mut self) -> impl IntoElement {
        let mut pill = h_flex()
            .relative()
            .h(px(30.))
            .px(px(12.))
            .gap(px(6.))
            .rounded(px(15.))
            .bg(self.accent)
            .text_color(white())
            .text_size(px(12.5))
            .font_weight(FontWeight::MEDIUM)
            .shadow(vec![BoxShadow {
                color: hsla(0., 0., 0., 0.22),
                offset: point(px(0.), px(6.)),
                blur_radius: px(18.),
                spread_radius: px(0.),
                inset: false,
            }])
            .child(ui::widgets::icon_el(self.icon, 13., white()))
            .child(self.label.clone());
        #[cfg(feature = "devtools")]
        {
            pill = pill.child(crate::devtools::drag_ghost_probe());
        }
        div().pl(self.pad.x).pt(self.pad.y).child(pill)
    }
}

const DRAG_GHOST_SCALE: f32 = 0.9;

/// 素材拖拽幽灵几何：幽灵取源盒的 90% 并在盒内居中（四周各内缩 5%）。
/// gpui-pre 把预览左上角锚定在源元素原点，因此该内缩让幽灵正好覆盖源盒
/// 中央 90% 区域，按压点在幽灵内的相对位置全程不变，起拖无跳变、移动跟手。
/// 图库图片本体幽灵与剪藏卡片幽灵共用这一套锚点。
pub(crate) fn drag_ghost_geometry(src_w: f32, src_h: f32) -> (f32, f32, f32, f32) {
    let pad = (1. - DRAG_GHOST_SCALE) * 0.5;
    (src_w * DRAG_GHOST_SCALE, src_h * DRAG_GHOST_SCALE, src_w * pad, src_h * pad)
}

/// 文字幽灵的贴光标偏移：左上角落在按压点右下 (16, 8)。
/// 预览原点=源元素原点，故内缩 = 按压点在元素内的偏移 + 该常量；
/// 移动时幽灵与光标保持恒定相对位置。
pub(crate) fn drag_pill_pad(cursor: Point<Pixels>) -> Point<Pixels> {
    cursor + point(px(16.), px(8.))
}

/// 剪藏卡片幽灵的封面条高度占比：只有「有封面且缩略图就绪」才画封面条，
/// 否则整张幽灵退化为标题卡（封面占比 0）。
pub(crate) fn card_ghost_cover_frac(
    has_cover: bool,
    thumb_ready: bool,
    cover_h: f32,
    card_h: f32,
) -> f32 {
    if has_cover && thumb_ready && card_h > 0.0 {
        (cover_h / card_h).clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// 拖拽幽灵统一圆角（逻辑 px）：剪藏卡片幽灵、封面裁切与图库图片本体幽灵
/// 都按这一个半径绘制，保证拖起来的观感与普通卡片一致（四角必须是圆的）。
pub(crate) const DRAG_GHOST_RADIUS: f32 = 10.;

/// 剪藏卡片拖拽幽灵：一张缩小版文章卡片（封面缩略图 + 两行标题 + 来源·时间）。
/// 与图库图片本体幽灵共用 `drag_ghost_geometry` 锚点，起拖无跳变、移动跟手。
pub(crate) struct DragCardGhost {
    /// 可见幽灵尺寸（原卡片 × 0.9）
    pub w: f32,
    pub h: f32,
    /// 补偿位移：让幽灵居中覆盖原卡片在源元素盒中的位置
    pub pad_x: f32,
    pub pad_y: f32,
    pub radius: f32,
    /// 封面条占幽灵高度的比例；0 = 无封面标题卡
    pub cover_frac: f32,
    pub thumb: Option<PathBuf>,
    pub body_bg: Hsla,
    pub border: Hsla,
    pub text: Hsla,
    pub muted: Hsla,
    pub badge: Hsla,
    pub shadow: Hsla,
    pub title: String,
    pub meta: String,
    pub count: usize,
    /// 缩略图走有界缓存，拖拽时也不碰全局无界资产缓存。
    pub image_cache: Entity<image_cache::BudgetedImageCache>,
}

impl Render for DragCardGhost {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.body()
    }
}

impl DragCardGhost {
    fn body(&mut self) -> impl IntoElement {
        let cover_h = self.h * self.cover_frac;
        let mut card = v_flex()
            .relative()
            .w(px(self.w))
            .h(px(self.h))
            .rounded(px(self.radius))
            .bg(self.body_bg)
            .border_1()
            .border_color(self.border)
            .overflow_hidden()
            .shadow(vec![BoxShadow {
                color: self.shadow,
                offset: point(px(0.), px(6.)),
                blur_radius: px(20.),
                spread_radius: px(0.),
                inset: false,
            }]);
        if let Some(path) = self.thumb.as_ref().filter(|_| cover_h > 0.5) {
            card = card.child(
                div()
                    .w_full()
                    .h(px(cover_h))
                    .flex_shrink_0()
                    // 封面条与幽灵同半径的顶角；图像再按内圆角自裁，四角不留直角白边。
                    .rounded_t(px(self.radius))
                    .overflow_hidden()
                    .child(
                        crate::ui::widgets::asset_img(path.as_path())
                            .size_full()
                            .rounded_t(px(crate::palette::inner_border_radius(self.radius, 1.0)))
                            .object_fit(ObjectFit::Cover)
                            .image_cache(&self.image_cache),
                    ),
            );
        }
        card = card.child(
            v_flex()
                .flex_1()
                .min_h(px(0.))
                .px(px(8.))
                .py(px(6.))
                .gap(px(2.))
                .justify_between()
                .child(
                    div()
                        .text_size(px(11.5))
                        .line_height(relative(1.3))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(self.text)
                        .line_clamp(2)
                        .child(self.title.clone()),
                )
                .child(
                    h_flex()
                        .gap(px(4.))
                        .items_center()
                        .min_w(px(0.))
                        .child(ui::widgets::icon_el(IconName::Globe, 9.5, self.muted))
                        .child(
                            div()
                                .text_size(px(10.))
                                .text_color(self.muted)
                                .text_ellipsis()
                                .child(self.meta.clone()),
                        ),
                ),
        );
        if self.count > 1 {
            card = card.child(
                div()
                    .absolute()
                    .top(px(6.))
                    .right(px(6.))
                    .h(px(18.))
                    .px(px(6.))
                    .rounded(px(6.))
                    .bg(self.badge)
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(hsla(0., 0., 1., 0.92))
                            .child(self.count.to_string()),
                    ),
            );
        }
        #[cfg(feature = "devtools")]
        {
            card = card.child(crate::devtools::drag_ghost_probe());
        }
        div().pl(px(self.pad_x)).pt(px(self.pad_y)).child(card)
    }
}

/// 素材拖拽幽灵：缩略图本体（替代旧文字药丸）。
/// gpui-pre 把预览左上角锚定在 `鼠标 - 按压点偏移`，即等价于被拖元素的原始位置；
/// 因此幽灵按「原缩略图盒 × 0.9」绘制、以 pad 内缩居中覆盖原缩略图，
/// 按压点在图内的相对位置全程不变，起拖无跳变、移动跟手。
pub(crate) struct DragThumbGhost {
    /// 可见幽灵尺寸（原盒 × 0.9）
    pub w: f32,
    pub h: f32,
    /// 补偿位移：让幽灵居中覆盖原缩略图在原元素盒中的位置
    pub pad_x: f32,
    pub pad_y: f32,
    pub radius: f32,
    pub thumb: Option<PathBuf>,
    pub bg: Hsla,
    pub border: Hsla,
    pub badge: Hsla,
    pub count: usize,
    /// 缩略图走有界缓存，拖拽时也不碰全局无界资产缓存。
    pub image_cache: Entity<image_cache::BudgetedImageCache>,
    pub native_preview: bool,
}

impl Render for DragThumbGhost {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        if self.native_preview {
            div()
        } else {
            self.body()
        }
    }
}

impl DragThumbGhost {
    pub(crate) fn start(
        mut self,
        payload: Option<DragOutPayload>,
        external_source: Option<&std::path::Path>,
        offset: Point<Pixels>,
        owner: &WeakEntity<AppView>,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        if let Some(payload) = payload {
            let _ = owner.update(cx, |app, cx| {
                let pointer = window.mouse_position();
                let local = (pointer.x.as_f32(), pointer.y.as_f32());
                let viewport = window.viewport_size();
                // Register before the next move so a fast outside release still opens.
                app.interaction.drag_out = Some(DragOutState {
                    payload,
                    eligible: true,
                    clip_popout: false,
                    outside: pointer_outside_viewport(
                        local,
                        (viewport.width.as_f32(), viewport.height.as_f32()),
                    ),
                    local,
                });
                if !app.interaction.copy_image_drag {
                    let grab = (
                        offset.x.as_f32() - self.pad_x,
                        offset.y.as_f32() - self.pad_y,
                    );
                    let point = crate::platform::compare_window::global_point(window, local);
                    let cached = external_source
                        .filter(|_| self.thumb.is_none())
                        .and_then(|source| app.external_drag_thumbnail(source));
                    let thumb = self.thumb.as_deref().or(cached.as_deref())
                        .filter(|path| Some(*path) != external_source);
                    self.native_preview = app.interaction.compare_drag_preview.start_anchored(
                        thumb,
                        (self.w, self.h),
                        self.radius,
                        grab,
                        point,
                        DRAG_GHOST_SCALE,
                        external_source.map(|source| (source, self.bg)),
                    );
                    if self.native_preview && thumb.is_none() {
                        if let Some(source) = external_source {
                            app.quiet.thumbs.request_pinned(&(source.to_path_buf(), 512), &app.bg);
                        }
                    }
                    if self.native_preview {
                        let outside = pointer_outside_viewport(
                            local,
                            (viewport.width.as_f32(), viewport.height.as_f32()),
                        );
                        app.interaction.compare_drag_preview.follow(
                            window, local, outside, false, (cx.reduce_motion() || !crate::motion::ui_motion_enabled()),
                        );
                    }
                }
            });
        }
        cx.new(|_| self)
    }

    fn body(&mut self) -> Div {
        let mut box_el = div()
            .relative()
            .w(px(self.w))
            .h(px(self.h))
            .rounded(px(self.radius));
        // 只有没有缩略图时才铺占位底色；图片自己铺满时再垫直角底色会从圆角渗出。
        if self.thumb.is_none() {
            box_el = box_el.bg(self.bg);
        }
        box_el = box_el
            .border_1()
            .border_color(self.border)
            .overflow_hidden()
            .shadow(vec![BoxShadow {
                color: hsla(0., 0., 0., 0.30),
                offset: point(px(0.), px(10.)),
                blur_radius: px(28.),
                spread_radius: px(0.),
                inset: false,
            }])
            .children(self.thumb.as_ref().map(|p| {
                crate::ui::widgets::asset_img(p.as_path())
                    .size_full()
                    .rounded(px(crate::palette::inner_border_radius(self.radius, 1.0)))
                    .object_fit(ObjectFit::Cover)
                    .image_cache(&self.image_cache)
            }));
        if self.count > 1 {
            box_el = box_el.child(
                div()
                    .absolute()
                    .bottom(px(7.))
                    .right(px(7.))
                    .h(px(18.))
                    .px(px(6.))
                    .rounded(px(6.))
                    .bg(self.badge)
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(hsla(0., 0., 1., 0.92))
                            .child(self.count.to_string()),
                    ),
            );
        }
        #[cfg(feature = "devtools")]
        {
            box_el = box_el.child(crate::devtools::drag_ghost_probe());
        }
        div().pl(px(self.pad_x)).pt(px(self.pad_y)).child(box_el)
    }
}
