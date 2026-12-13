use super::{card_ghost_cover_frac, drag_ghost_geometry, drag_pill_pad};
use gpui_kit::{point, px};

fn approx(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.01
}

/// 幽灵 0.9× 源盒居中：按压点在幽灵内的相对位置 = 按压点 − 内缩，
/// 源盒中心必须映射到幽灵中心，四角映射到幽灵四角（起拖无跳变）。
#[test]
fn thumb_ghost_covers_source_box_center() {
    for (src_w, src_h) in [(200., 120.), (360., 208.), (34., 34.)] {
        let (w, h, pad_x, pad_y) = drag_ghost_geometry(src_w, src_h);
        assert!(approx(w, src_w * 0.9) && approx(h, src_h * 0.9));
        assert!(approx(pad_x * 2. + w, src_w) && approx(pad_y * 2. + h, src_h));
        // 源盒中心 → 幽灵中心
        assert!(approx(src_w / 2. - pad_x, w / 2.));
        assert!(approx(src_h / 2. - pad_y, h / 2.));
        // 幽灵边界对应的源盒点 → 幽灵四角
        for (x, y) in [
            (pad_x, pad_y),
            (pad_x + w, pad_y),
            (pad_x, pad_y + h),
            (pad_x + w, pad_y + h),
        ] {
            let gx = x - pad_x;
            let gy = y - pad_y;
            assert!(
                approx(gx, 0.) || approx(gx, w),
                "边界点水平方向必须落在幽灵边缘：{gx} vs {w}"
            );
            assert!(
                approx(gy, 0.) || approx(gy, h),
                "边界点垂直方向必须落在幽灵边缘：{gy} vs {h}"
            );
        }
    }
}

/// 文字幽灵按按压偏移贴光标：幽灵左上角 = 光标 + (16, 8)，全程恒定。
#[test]
fn pill_ghost_trails_cursor_by_constant_offset() {
    assert_eq!(
        drag_pill_pad(point(px(40.), px(80.))),
        point(px(56.), px(88.))
    );
    assert_eq!(drag_pill_pad(point(px(0.), px(0.))), point(px(16.), px(8.)));
}

/// 剪藏卡片幽灵：只有「有封面且缩略图就绪」才画封面条，否则退化为标题卡。
#[test]
fn card_ghost_cover_only_when_thumb_ready() {
    // 有封面 + 缩略图就绪：封面条占比 = 封面高 / 卡片高。
    assert!(approx(
        card_ghost_cover_frac(true, true, 126., 190.),
        126. / 190.
    ));
    // 无封面 / 缩略图未就绪 / 卡片高为 0：一律标题卡。
    assert_eq!(card_ghost_cover_frac(false, true, 126., 190.), 0.);
    assert_eq!(card_ghost_cover_frac(true, false, 126., 190.), 0.);
    assert_eq!(card_ghost_cover_frac(true, true, 126., 0.), 0.);
    // 异常封面高被夹到 [0, 1]。
    assert_eq!(card_ghost_cover_frac(true, true, 400., 190.), 1.);
}

/// 统一 10px 圆角：封面按「外半径 − 1px 边框」裁切，四角与普通卡片一致。
#[test]
fn ghost_radius_is_locked_to_10() {
    assert_eq!(super::DRAG_GHOST_RADIUS, 10.);
    assert!(approx(
        crate::palette::inner_border_radius(super::DRAG_GHOST_RADIUS, 1.0),
        9.
    ));
}
