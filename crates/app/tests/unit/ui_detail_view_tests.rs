
use super::{
    detail_toolbar_pads, filmstrip_window, space_press_action, space_release_action, SpacePress,
    SpaceRelease,
};
use crate::ui::image_viewer::{zoom_label, ViewerRect, ViewerViewport};
use crate::PreviewMode;
use std::time::Duration;
use web_time::Instant;

#[test]
fn space_press_prioritizes_selection_then_hover() {
    assert_eq!(
        space_press_action(None, Some(3), Some(1), 8, false, false),
        SpacePress::Open(3)
    );
    assert_eq!(
        space_press_action(None, None, Some(2), 8, false, false),
        SpacePress::Open(2)
    );
    assert_eq!(
        space_press_action(None, None, None, 8, false, false),
        SpacePress::Ignore
    );
    assert_eq!(
        space_press_action(Some(PreviewMode::QuickLook), Some(3), Some(1), 8, false, false),
        SpacePress::CloseQuickLook
    );
    assert_eq!(
        space_press_action(Some(PreviewMode::Detail), Some(3), Some(1), 8, false, false),
        SpacePress::Ignore
    );
    assert_eq!(
        space_press_action(None, Some(9), Some(1), 8, false, false),
        SpacePress::Open(1)
    );
    // 长按连发 / 按住期间不能把刚打开的快看关掉。
    assert_eq!(
        space_press_action(Some(PreviewMode::QuickLook), Some(3), Some(1), 8, true, true),
        SpacePress::Ignore
    );
    assert_eq!(
        space_press_action(Some(PreviewMode::Detail), Some(3), Some(1), 8, false, true),
        SpacePress::Ignore
    );
}

#[test]
fn space_release_short_keeps_and_long_closes() {
    let now = Instant::now();
    assert_eq!(space_release_action(None, now), SpaceRelease::Ignore);
    assert_eq!(
        space_release_action(Some(now - Duration::from_millis(120)), now),
        SpaceRelease::Keep
    );
    assert_eq!(
        space_release_action(Some(now - Duration::from_millis(300)), now),
        SpaceRelease::Close
    );
    assert_eq!(
        space_release_action(Some(now - Duration::from_millis(800)), now),
        SpaceRelease::Close
    );
}

#[test]
fn detail_toolbar_avoids_window_controls() {
    // Windows：检查器收起时右侧必须让出 124px 窗口控制区；展开后内容已避开。
    assert_eq!(detail_toolbar_pads(false, true, 0.0, false), (14.0, 124.0));
    assert_eq!(detail_toolbar_pads(false, true, 224.0, true), (14.0, 14.0));
    // macOS：侧栏收起时红绿灯侵入左侧，安全区为 92px（macOS 26 液态玻璃）；展开后至少 14px。
    assert_eq!(detail_toolbar_pads(true, false, 0.0, false), (92.0, 14.0));
    assert_eq!(detail_toolbar_pads(true, false, 224.0, true), (14.0, 14.0));
    // 网页演示：沿用 macOS 左上角圆点，右上角没有窗口控制按钮，右侧不避让。
    assert_eq!(detail_toolbar_pads(false, false, 0.0, false), (14.0, 14.0));
}

#[test]
fn zoom_label_distinguishes_fit_from_actual_pixels() {
    let vp = ViewerViewport::new(
        ViewerRect::new(0.0, 0.0, 960.0, 576.0),
        Some((3000.0, 2000.0)),
    );
    // 适应基准倍率显示「适应」；手动缩放显示相对真实像素的百分比。
    assert_eq!(zoom_label(&vp, vp.base_scale()), "适应");
    assert_eq!(zoom_label(&vp, 0.62), "62%");
    assert_eq!(zoom_label(&vp, 1.0), "100%");
    assert_eq!(zoom_label(&vp, 2.0), "200%");
    assert_eq!(zoom_label(&vp, 0.9), "90%");
}

#[test]
fn filmstrip_window_boundaries() {
    assert_eq!(filmstrip_window(0, 0, 24), 0..0);
    assert_eq!(filmstrip_window(1, 0, 24), 0..1);
    assert_eq!(filmstrip_window(5, 2, 24), 0..5);
    assert_eq!(filmstrip_window(100, 0, 24), 0..49);
    assert_eq!(filmstrip_window(100, 50, 24), 26..75);
    assert_eq!(filmstrip_window(100, 99, 24), 51..100);
    assert_eq!(filmstrip_window(10, 10, 24), 0..0);
}
