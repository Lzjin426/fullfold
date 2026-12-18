//! iCloud 底栏缩放滑块实体初始化与事件订阅。

use gpui_kit::component::slider::{SliderEvent, SliderState, SliderValue};
use gpui_kit::{AppContext, Context, Entity, Subscription};

use crate::AppView;

pub(super) fn init(
    cx: &mut Context<AppView>,
    tile_scale: f32,
) -> (Entity<SliderState>, Subscription) {
    let slider = cx.new(|_| {
        SliderState::new()
            .min(140.0)
            .max(360.0)
            .step(28.0)
            .default_value(tile_scale)
    });
    let sub = cx.subscribe(&slider, |this: &mut AppView, _, ev: &SliderEvent, cx| {
        let value = match ev {
            SliderEvent::Change(SliderValue::Single(v))
            | SliderEvent::Release(SliderValue::Single(v)) => *v,
            _ => return,
        };
        this.set_tile_scale_value(value, cx);
    });
    (slider, sub)
}
