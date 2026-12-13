//! Inspector widgets.

use super::*;

impl AppView {
    pub(super) fn insp_action_btn(&self, key: &str, icon: IconName, label: &str, danger: bool) -> Stateful<Div> {
        let p = self.palette;
        let hover = self.hover_value(key);
        let kind = if danger {
            TextButtonKind::DangerSoft
        } else {
            TextButtonKind::Secondary
        };
        let (_, fg, _) = text_button_style(&p, kind, hover);
        text_button(&p, key, kind, hover)
            .flex_1()
            .h(px(metrics::CONTROL_STD))
            .px(px(6.))
            .gap(px(6.))
            .cursor_pointer()
            .child(icon_el(icon, metrics::ICON_ROW, fg))
            .child(t_body().child(label.to_string()))
    }
}
